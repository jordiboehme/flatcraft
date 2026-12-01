// FlatCraft website: the theme toggle and the phone menu. No tracking, no requests.
(function () {
  "use strict";

  var KEY = "flatcraft-theme";
  var root = document.documentElement;
  var darkQuery = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;

  function stored() {
    try {
      var t = window.localStorage.getItem(KEY);
      return t === "light" || t === "dark" ? t : null;
    } catch (e) {
      return null;
    }
  }

  function store(t) {
    try {
      window.localStorage.setItem(KEY, t);
    } catch (e) {
      // Storage can be blocked. The toggle still works for this page view.
    }
  }

  function effective() {
    var t = root.getAttribute("data-theme");
    if (t === "light" || t === "dark") return t;
    return darkQuery && darkQuery.matches ? "dark" : "light";
  }

  // A <picture> source with media="(prefers-color-scheme: dark)" follows the
  // system, not the toggle. When the visitor picked a theme, point every dark
  // source at that choice; otherwise give the system query back.
  function syncPictures(choice) {
    var sources = document.querySelectorAll("source[data-theme-source]");
    for (var i = 0; i < sources.length; i++) {
      var s = sources[i];
      if (!s.hasAttribute("data-media")) s.setAttribute("data-media", s.getAttribute("media") || "");
      if (choice === "dark") s.setAttribute("media", "all");
      else if (choice === "light") s.setAttribute("media", "not all");
      else s.setAttribute("media", s.getAttribute("data-media"));
    }
  }

  function syncButton() {
    var btn = document.querySelector(".theme-toggle");
    if (!btn) return;
    var next = effective() === "dark" ? "light" : "dark";
    btn.setAttribute("aria-label", "Switch to the " + next + " theme");
    btn.setAttribute("title", "Switch to the " + next + " theme");
  }

  function apply(choice) {
    if (choice) root.setAttribute("data-theme", choice);
    else root.removeAttribute("data-theme");
    syncPictures(choice);
    syncButton();
  }

  apply(stored());

  var toggle = document.querySelector(".theme-toggle");
  if (toggle) {
    toggle.addEventListener("click", function () {
      var next = effective() === "dark" ? "light" : "dark";
      store(next);
      apply(next);
    });
  }

  if (darkQuery) {
    var onChange = function () {
      if (!stored()) apply(null);
    };
    if (darkQuery.addEventListener) darkQuery.addEventListener("change", onChange);
    else if (darkQuery.addListener) darkQuery.addListener(onChange);
  }

  // Phone menu.
  var menuBtn = document.querySelector(".menu-toggle");
  var nav = document.getElementById("site-nav");
  if (menuBtn && nav) {
    var setOpen = function (open) {
      nav.classList.toggle("open", open);
      menuBtn.setAttribute("aria-expanded", open ? "true" : "false");
    };
    menuBtn.addEventListener("click", function () {
      setOpen(!nav.classList.contains("open"));
    });
    nav.addEventListener("click", function (e) {
      if (e.target.closest("a")) setOpen(false);
    });
    document.addEventListener("keydown", function (e) {
      if (e.key === "Escape" && nav.classList.contains("open")) {
        setOpen(false);
        menuBtn.focus();
      }
    });
  }
})();
