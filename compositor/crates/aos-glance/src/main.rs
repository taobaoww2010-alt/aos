//! AOS 速览面板：世界时钟 / 天气 / 日历
//!
//! 一块全屏 overlay：`Super+G` 打开，`Esc` 关闭。键盘 `←` / `→` 翻月、`t`
//! 回到今天、`r` 刷新天气。天气在后台线程用 `curl` 拉取，失败只影响天气块，
//! 时钟与日历照常工作。

slint::include_modules!();

mod calendar;
mod weather;
mod world;

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use aos_ipc::{Event, IpcClient, Request};
use aos_shell_kit::app::{ShellAction, ShellApp, ShellEvent};
use aos_shell_kit::i18n::{self, Lang};
use chrono::Datelike;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// 天气刷新间隔
const FETCH_INTERVAL: Duration = Duration::from_secs(600);

/// UI 回调交给主循环的动作
enum Out {
    ShiftMonth(i32),
    Today,
    Close,
}

struct GlanceApp {
    ipc: Option<IpcClient>,
    tx: Sender<Out>,
    rx: Receiver<Out>,
    wired: bool,
    lang: Lang,
    /// 当前显示的月份
    cursor: (i32, u32),
    today: chrono::NaiveDate,
    weather: Option<weather::Report>,
    weather_error: String,
    fetch_tx: Sender<Result<weather::Report, String>>,
    fetch_rx: Receiver<Result<weather::Report, String>>,
    fetching: bool,
    fetch_at: Option<Instant>,
    /// 上次绘制的秒数，用来避免每 500ms 无意义重建模型
    last_second: Option<i64>,
    dirty: bool,
    closing: bool,
}

impl GlanceApp {
    fn new() -> Self {
        let today = chrono::Local::now().date_naive();
        let (tx, rx) = mpsc::channel();
        let (fetch_tx, fetch_rx) = mpsc::channel();
        Self {
            ipc: None,
            tx,
            rx,
            wired: false,
            lang: i18n::current(),
            cursor: (today.year(), today.month()),
            today,
            weather: None,
            weather_error: String::new(),
            fetch_tx,
            fetch_rx,
            fetching: false,
            fetch_at: None,
            last_second: None,
            dirty: true,
            closing: false,
        }
    }

    fn ensure_ipc(&mut self) {
        if self.ipc.is_some() {
            return;
        }
        match IpcClient::connect(aos_ipc::default_socket_path()) {
            Ok(mut client) => {
                let _ = client.send(&Request::Subscribe {
                    name: "aos-glance".into(),
                });
                self.ipc = Some(client);
            }
            Err(error) => tracing::debug!(%error, "等待合成器 IPC"),
        }
    }

    fn poll_ipc(&mut self, ui: &Glance) {
        let events = self
            .ipc
            .as_mut()
            .map(|client| client.poll())
            .unwrap_or_default();
        for event in events {
            if let Event::ThemeChanged { theme } = event {
                aos_shell_kit::apply_theme!(ui, &theme);
            }
        }
    }

    fn wire(&mut self, ui: &Glance) {
        if self.wired {
            return;
        }
        self.wired = true;
        let tx = self.tx.clone();
        ui.on_shift_month(move |delta| {
            let _ = tx.send(Out::ShiftMonth(delta));
        });
        let tx = self.tx.clone();
        ui.on_goto_today(move || {
            let _ = tx.send(Out::Today);
        });
        let tx = self.tx.clone();
        ui.on_dismiss(move || {
            let _ = tx.send(Out::Close);
        });
    }

    fn handle_actions(&mut self) {
        while let Ok(action) = self.rx.try_recv() {
            match action {
                Out::ShiftMonth(delta) => self.shift_month(delta),
                Out::Today => {
                    self.cursor = (self.today.year(), self.today.month());
                    self.dirty = true;
                }
                Out::Close => self.closing = true,
            }
        }
    }

    fn shift_month(&mut self, delta: i32) {
        self.cursor = calendar::shift(self.cursor.0, self.cursor.1, delta);
        self.dirty = true;
    }

    /// 语言热切换：比对 `~/.config/aos/locale`
    fn sync_lang(&mut self, ui: &Glance) {
        let lang = i18n::current();
        if lang == self.lang {
            return;
        }
        self.lang = lang;
        ui.global::<Tr>().set_en(lang.is_en());
        self.dirty = true;
    }

    fn start_fetch(&mut self) {
        if self.fetching {
            return;
        }
        self.fetching = true;
        self.fetch_at = Some(Instant::now());
        weather::spawn(self.fetch_tx.clone());
    }

    fn poll_fetch(&mut self, ui: &Glance) {
        if let Ok(result) = self.fetch_rx.try_recv() {
            self.fetching = false;
            match result {
                Ok(report) => {
                    self.weather = Some(report);
                    self.weather_error.clear();
                }
                Err(error) => {
                    tracing::warn!(%error, "天气拉取失败");
                    self.weather = None;
                    self.weather_error = error;
                }
            }
            self.render_weather(ui);
        }
    }

    fn render_clocks(&self, ui: &Glance, local: &world::Clock) {
        let en = self.lang.is_en();
        let rows: Vec<ClockRow> = world::CITIES
            .iter()
            .map(|city| {
                let now = world::city_now(city);
                let delta = world::day_delta(&now, local);
                ClockRow {
                    city: if en { city.en } else { city.zh }.into(),
                    zone: world::offset_label(now.utc_offset).into(),
                    time: format!("{:02}:{:02}", now.hour, now.minute).into(),
                    day: day_label(delta, en).into(),
                    today: delta == 0,
                }
            })
            .collect();
        ui.set_clocks(ModelRc::new(VecModel::from(rows)));
    }

    fn render_weather(&self, ui: &Glance) {
        let en = self.lang.is_en();
        match &self.weather {
            Some(report) => {
                ui.set_weather_place(report.place.as_str().into());
                ui.set_weather_temp(format!("{}°", report.now.temp).into());
                let (glyph, zh, english) = weather::describe(report.now.code);
                ui.set_weather_glyph(glyph.into());
                ui.set_weather_condition(if en { english } else { zh }.into());
                ui.set_weather_meta(weather_meta(&report.now, en).into());
                ui.set_weather_updated(
                    if en {
                        "10 MIN REFRESH · R TO RETRY"
                    } else {
                        "10 分钟刷新 · R 重试"
                    }
                    .into(),
                );

                let rows: Vec<DayRow> = report
                    .days
                    .iter()
                    .map(|day| {
                        let date = chrono::NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok();
                        let weekday = date
                            .map(|date| {
                                calendar::weekday_label(date.weekday().num_days_from_monday(), en)
                            })
                            .unwrap_or("--");
                        let short = date
                            .map(|date| format!("{:02}-{:02}", date.month(), date.day()))
                            .unwrap_or_else(|| day.date.clone());
                        let (glyph, zh, english) = weather::describe(day.code);
                        DayRow {
                            label: weekday.into(),
                            date: short.into(),
                            glyph: glyph.into(),
                            condition: (if en { english } else { zh }).into(),
                            range: format!("{}° / {}°", day.low, day.high).into(),
                        }
                    })
                    .collect();
                ui.set_forecast(ModelRc::new(VecModel::from(rows)));
            }
            None => {
                ui.set_weather_place(weather::place().into());
                ui.set_weather_temp("--°".into());
                ui.set_weather_glyph("N/A".into());
                ui.set_weather_condition(
                    if en {
                        "NO WEATHER DATA"
                    } else {
                        "暂无天气数据"
                    }
                    .into(),
                );
                let detail = if self.weather_error.is_empty() {
                    if en {
                        "Waiting for the first fetch".to_string()
                    } else {
                        "等待首次拉取".to_string()
                    }
                } else {
                    one_line(&self.weather_error)
                };
                ui.set_weather_meta(detail.into());
                ui.set_weather_updated(
                    if en {
                        "OFFLINE · R TO RETRY"
                    } else {
                        "离线 · R 重试"
                    }
                    .into(),
                );
                ui.set_forecast(ModelRc::new(VecModel::from(Vec::<DayRow>::new())));
            }
        }
    }

    fn render_calendar(&self, ui: &Glance) {
        let en = self.lang.is_en();
        let (year, month) = self.cursor;
        ui.set_month_label(calendar::month_label(year, month, en).into());
        let names: Vec<SharedString> = calendar::weekdays(en)
            .into_iter()
            .map(SharedString::from)
            .collect();
        ui.set_weekdays(ModelRc::new(VecModel::from(names)));

        let cells = calendar::grid(year, month, self.today);
        let weeks: Vec<CalWeek> = cells
            .chunks(calendar::DAYS)
            .map(|chunk| CalWeek {
                cells: ModelRc::new(VecModel::from(
                    chunk
                        .iter()
                        .map(|cell| CalCell {
                            day: cell.day.to_string().into(),
                            in_month: cell.in_month,
                            today: cell.today,
                            weekend: cell.weekend,
                        })
                        .collect::<Vec<CalCell>>(),
                )),
            })
            .collect();
        ui.set_weeks(ModelRc::new(VecModel::from(weeks)));
        ui.set_today_label(if en { "TODAY" } else { "今天" }.into());
        ui.set_hint(
            if en {
                "← → MONTH   T TODAY   R REFRESH   ESC CLOSE"
            } else {
                "← → 翻月   T 今天   R 刷新天气   ESC 关闭"
            }
            .into(),
        );
    }

    fn render_all(&mut self, ui: &Glance) {
        let local = world::local_now();
        self.render_clocks(ui, &local);
        self.render_weather(ui);
        self.render_calendar(ui);
        self.last_second = Some(second_of_day(&local));
        self.dirty = false;
    }

    fn pump(&mut self, ui: &Glance) -> ShellAction {
        self.ensure_ipc();
        self.poll_ipc(ui);
        self.handle_actions();
        self.poll_fetch(ui);

        let due = self
            .fetch_at
            .map(|at| at.elapsed() >= FETCH_INTERVAL)
            .unwrap_or(true);
        if due {
            self.start_fetch();
        }

        let local = world::local_now();
        let second = second_of_day(&local);
        if self.dirty || Some(second) != self.last_second {
            if let Some(date) = chrono::NaiveDate::from_ymd_opt(local.year, local.month, local.day)
            {
                self.today = date;
            }
            self.render_clocks(ui, &local);
            self.render_weather(ui);
            self.render_calendar(ui);
            self.last_second = Some(second);
            self.dirty = false;
        }

        if self.closing {
            ShellAction::Exit
        } else {
            ShellAction::Continue
        }
    }

    fn on_key(&mut self, keysym: Keysym, text: Option<String>) -> ShellAction {
        match keysym {
            Keysym::Escape => return ShellAction::Exit,
            Keysym::Left => self.shift_month(-1),
            Keysym::Right => self.shift_month(1),
            _ => {
                if let Some(ch) = text.and_then(|text| text.chars().next()) {
                    match ch.to_ascii_lowercase() {
                        't' => {
                            self.cursor = (self.today.year(), self.today.month());
                            self.dirty = true;
                        }
                        'r' => {
                            self.fetch_at = None;
                            self.start_fetch();
                        }
                        '[' => self.shift_month(-1),
                        ']' => self.shift_month(1),
                        _ => {}
                    }
                }
            }
        }
        ShellAction::Continue
    }
}

impl ShellApp for GlanceApp {
    type Ui = Glance;

    fn build_ui() -> Glance {
        let ui = Glance::new().expect("创建速览 UI 失败");
        ui.global::<Tr>().set_en(i18n::current().is_en());
        ui
    }

    fn namespace() -> &'static str {
        "aos-glance"
    }

    fn layer() -> Layer {
        Layer::Overlay
    }

    fn anchor() -> Anchor {
        Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT
    }

    fn exclusive_zone() -> i32 {
        -1
    }

    fn size() -> (u32, u32) {
        (0, 0)
    }

    fn keyboard_interactivity() -> KeyboardInteractivity {
        KeyboardInteractivity::Exclusive
    }

    fn on_event(&mut self, ui: &Glance, event: ShellEvent) -> ShellAction {
        self.sync_lang(ui);
        match event {
            ShellEvent::Key { keysym, text, .. } => {
                self.wire(ui);
                let action = self.on_key(keysym, text);
                if action == ShellAction::Exit {
                    return action;
                }
                self.pump(ui)
            }
            ShellEvent::Tick => {
                self.wire(ui);
                self.pump(ui)
            }
            ShellEvent::Configure { .. } => {
                self.wire(ui);
                self.render_all(ui);
                ShellAction::Continue
            }
            _ => ShellAction::Continue,
        }
    }
}

fn second_of_day(clock: &world::Clock) -> i64 {
    (clock.hour * 3600 + clock.minute * 60 + clock.second) as i64
}

fn day_label(delta: i64, en: bool) -> String {
    match delta {
        0 => {
            if en {
                "TODAY".to_string()
            } else {
                "今天".to_string()
            }
        }
        delta if delta > 0 => format!("+{delta}"),
        delta => format!("{delta}"),
    }
}

fn weather_meta(now: &weather::Now, en: bool) -> String {
    if en {
        format!(
            "FEELS {}°   RH {}%   WIND {} km/h",
            now.feels, now.humidity, now.wind
        )
    } else {
        format!(
            "体感 {}°   湿度 {}%   风速 {} km/h",
            now.feels, now.humidity, now.wind
        )
    }
}

/// curl 错误可能带换行，压成一行再截断
fn one_line(text: &str) -> String {
    let flattened: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flattened.chars().take(64).collect()
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("AOS 速览面板启动");
    let mut app = GlanceApp::new();
    app.ensure_ipc();
    aos_shell_kit::run(app)
}
