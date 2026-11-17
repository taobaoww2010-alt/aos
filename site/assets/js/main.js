(function () {
  'use strict';

  var reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  /* ---------- theme switcher ---------- */
  var themes = [
    { id: 'tokyo-night', name: 'Tokyo Night', color: '#1a1b26' },
    { id: 'mocha', name: 'Catppuccin Mocha', color: '#1e1e2e' },
    { id: 'gruvbox', name: 'Gruvbox', color: '#282828' },
    { id: 'latte', name: 'Catppuccin Latte', color: '#eff1f5' }
  ];
  var themeBtn = document.getElementById('themeBtn');
  var themeName = document.getElementById('themeName');
  var themeNote = document.getElementById('themeNote');
  var metaTheme = document.getElementById('metaTheme');

  function themeIndex(id) {
    for (var i = 0; i < themes.length; i++) {
      if (themes[i].id === id) return i;
    }
    return 0;
  }

  function applyTheme(id) {
    var t = themes[themeIndex(id)];
    document.documentElement.setAttribute('data-theme', t.id);
    if (themeName) themeName.textContent = t.name;
    if (themeNote) themeNote.textContent = t.name;
    if (metaTheme) metaTheme.setAttribute('content', t.color);
    try { localStorage.setItem('aos-theme', t.id); } catch (e) { /* ignore */ }
  }

  function cycleTheme() {
    var current = document.documentElement.getAttribute('data-theme') || 'tokyo-night';
    var next = themes[(themeIndex(current) + 1) % themes.length];
    applyTheme(next.id);
  }

  if (themeBtn) themeBtn.addEventListener('click', cycleTheme);
  document.addEventListener('keydown', function (e) {
    if (e.key !== 't' && e.key !== 'T') return;
    var tag = (e.target && e.target.tagName) || '';
    if (tag === 'INPUT' || tag === 'TEXTAREA' || (e.target && e.target.isContentEditable)) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    cycleTheme();
  });
  applyTheme(document.documentElement.getAttribute('data-theme') || 'tokyo-night');

  /* ---------- reveal on scroll ---------- */
  var revealEls = document.querySelectorAll('.reveal');
  if ('IntersectionObserver' in window && !reduceMotion) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          entry.target.classList.add('is-in');
          io.unobserve(entry.target);
        }
      });
    }, { threshold: 0.12, rootMargin: '0px 0px -6% 0px' });
    revealEls.forEach(function (el) { io.observe(el); });
  } else {
    revealEls.forEach(function (el) { el.classList.add('is-in'); });
  }

  /* ---------- typed headline ---------- */
  var typedEls = document.querySelectorAll('[data-typed]');
  function typeTitle(el) {
    var text = el.getAttribute('data-typed');
    if (!text || el.dataset.done === '1') return;
    if (reduceMotion) {
      el.textContent = text;
      el.classList.add('is-done');
      el.dataset.done = '1';
      return;
    }
    el.textContent = '';
    var i = 0;
    (function step() {
      el.textContent = text.slice(0, i);
      i += 1;
      if (i <= text.length) {
        setTimeout(step, 52);
      } else {
        el.dataset.done = '1';
        el.classList.add('is-done');
      }
    })();
  }
  if ('IntersectionObserver' in window) {
    var typedIO = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          typeTitle(entry.target);
          typedIO.unobserve(entry.target);
        }
      });
    }, { threshold: 0.4 });
    typedEls.forEach(function (el) { typedIO.observe(el); });
  } else {
    typedEls.forEach(typeTitle);
  }

  /* ---------- interface tabs ---------- */
  var tabs = Array.prototype.slice.call(document.querySelectorAll('.showcase__tabs [role="tab"]'));
  var panels = {
    desktop: document.getElementById('panel-desktop'),
    welcome: document.getElementById('panel-welcome'),
    agent: document.getElementById('panel-agent'),
    menu: document.getElementById('panel-menu')
  };
  function activate(tab) {
    tabs.forEach(function (t) {
      var active = t === tab;
      t.classList.toggle('is-active', active);
      t.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    Object.keys(panels).forEach(function (key) {
      var p = panels[key];
      if (!p) return;
      var active = key === tab.dataset.tab;
      p.classList.toggle('is-active', active);
      if (active) { p.removeAttribute('hidden'); } else { p.setAttribute('hidden', ''); }
    });
  }
  tabs.forEach(function (tab, idx) {
    tab.addEventListener('click', function () { activate(tab); });
    tab.addEventListener('keydown', function (e) {
      var dir = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
      if (!dir) return;
      e.preventDefault();
      var next = tabs[(idx + dir + tabs.length) % tabs.length];
      next.focus();
      activate(next);
    });
  });
})();
