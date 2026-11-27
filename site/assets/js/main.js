(function () {
  'use strict';

  var reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  /* ---------- theme switcher ---------- */
  var themes = [
    { id: 'tokyo-night', name: 'Tokyo Night', color: '#1a1b26' },
    { id: 'mocha', name: 'Catppuccin Mocha', color: '#1e1e2e' },
    { id: 'gruvbox', name: 'Gruvbox', color: '#282828' },
    { id: 'latte', name: 'Catppuccin Latte', color: '#eff1f5' },
    { id: 'rose', name: 'Catppuccin Rose', color: '#fde8e3' },
    { id: 'everforest', name: 'Everforest', color: '#2d353b' },
    { id: 'dracula', name: 'Dracula', color: '#282a36' },
    { id: 'nord', name: 'Nord', color: '#2e3440' }
  ];
  var themeBtn = document.getElementById('themeBtn');
  var themeBtnMobile = document.getElementById('themeBtnMobile');
  var themeName = document.getElementById('themeName');
  var themeNameMobile = document.getElementById('themeNameMobile');
  var themeNote = document.getElementById('themeNote');
  var themeNoteGallery = document.getElementById('themeNoteGallery');
  var themeGallery = document.getElementById('themeGallery');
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
    if (themeNameMobile) themeNameMobile.textContent = t.name;
    if (themeNote) themeNote.textContent = t.name;
    if (themeNoteGallery) themeNoteGallery.textContent = t.name;
    if (themeGallery) {
      Array.prototype.forEach.call(themeGallery.querySelectorAll('.swatch'), function (sw) {
        var active = sw.getAttribute('data-theme-id') === t.id;
        sw.classList.toggle('is-active', active);
        sw.setAttribute('aria-pressed', active ? 'true' : 'false');
      });
    }
    if (metaTheme) metaTheme.setAttribute('content', t.color);
    try { localStorage.setItem('aos-theme', t.id); } catch (e) { /* ignore */ }
  }

  function cycleTheme() {
    var current = document.documentElement.getAttribute('data-theme') || 'tokyo-night';
    var next = themes[(themeIndex(current) + 1) % themes.length];
    applyTheme(next.id);
  }

  if (themeBtn) themeBtn.addEventListener('click', cycleTheme);
  if (themeBtnMobile) themeBtnMobile.addEventListener('click', cycleTheme);
  if (themeGallery) {
    themeGallery.addEventListener('click', function (e) {
      var sw = e.target.closest ? e.target.closest('.swatch') : null;
      if (sw) applyTheme(sw.getAttribute('data-theme-id'));
    });
  }
  document.addEventListener('keydown', function (e) {
    if (e.key !== 't' && e.key !== 'T') return;
    var tag = (e.target && e.target.tagName) || '';
    if (tag === 'INPUT' || tag === 'TEXTAREA' || (e.target && e.target.isContentEditable)) return;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    cycleTheme();
  });
  applyTheme(document.documentElement.getAttribute('data-theme') || 'tokyo-night');

  /* ---------- hero stagger (must not depend on scroll) ---------- */
  var staggerEls = document.querySelectorAll('.stagger');
  window.requestAnimationFrame(function () {
    Array.prototype.forEach.call(staggerEls, function (el, idx) {
      el.style.transitionDelay = (0.08 * idx + 0.12) + 's';
      el.classList.add('is-in');
    });
  });

  /* ---------- mobile drawer ---------- */
  var drawer = document.getElementById('drawer');
  var menuBtn = document.getElementById('menuBtn');
  var drawerClose = document.getElementById('drawerClose');
  var drawerTimer = null;

  function openDrawer() {
    if (!drawer || !drawer.hidden) return;
    clearTimeout(drawerTimer);
    drawer.hidden = false;
    window.requestAnimationFrame(function () { drawer.classList.add('is-open'); });
    document.body.style.overflow = 'hidden';
    if (menuBtn) menuBtn.setAttribute('aria-expanded', 'true');
    var first = drawer.querySelector('.drawer__nav a');
    if (first) first.focus();
  }

  function closeDrawer(restoreFocus) {
    if (!drawer || drawer.hidden) return;
    drawer.classList.remove('is-open');
    document.body.style.overflow = '';
    if (menuBtn) {
      menuBtn.setAttribute('aria-expanded', 'false');
      if (restoreFocus) menuBtn.focus();
    }
    drawerTimer = setTimeout(function () { drawer.hidden = true; }, 300);
  }

  if (menuBtn) {
    menuBtn.addEventListener('click', function () {
      if (drawer && drawer.hidden) openDrawer(); else closeDrawer(true);
    });
  }
  if (drawerClose) drawerClose.addEventListener('click', function () { closeDrawer(true); });
  if (drawer) {
    drawer.addEventListener('click', function (e) {
      if (e.target && e.target.getAttribute && e.target.getAttribute('data-close') === '1') {
        closeDrawer(true);
      }
      if (e.target && e.target.closest && e.target.closest('.drawer__nav a, .drawer__foot a')) {
        closeDrawer(false);
      }
    });
  }
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && drawer && !drawer.hidden) closeDrawer(true);
  });
  window.addEventListener('resize', function () {
    if (window.innerWidth > 960) closeDrawer(false);
  });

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
