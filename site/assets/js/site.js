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

  // Download button: pick the file for this computer. Without JS it points
  // at the full list, which works on its own.
  var dlButton = document.getElementById("dl-button");
  var dlLabel = document.getElementById("dl-label");
  var dlHint = document.getElementById("dl-hint");
  if (dlButton && dlLabel && dlHint) {
    var base = "https://github.com/jordiboehme/flatcraft/releases/latest/download/";
    var ua = navigator.userAgent || "";
    var platform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
    var mobile = /Android|iPhone|iPad|iPod/i.test(ua) || (navigator.userAgentData && navigator.userAgentData.mobile);
    var os = null;
    if (!mobile) {
      if (/Mac/i.test(platform) || /Macintosh/i.test(ua)) os = "mac";
      else if (/Win/i.test(platform) || /Windows/i.test(ua)) os = "windows";
      else if (/Linux|X11/i.test(platform) || /Linux|X11/i.test(ua)) os = "linux";
    }
    var arm = /aarch64|arm64|armv8/i.test(platform + " " + ua);
    var setHint = function (text) {
      dlHint.textContent = text;
      dlHint.hidden = !text;
    };
    var show = function () {
      if (os === "mac") {
        dlButton.href = base + "FlatCraft-macos-universal.dmg";
        dlLabel.textContent = "Download for macOS";
        setHint("One app for Apple silicon and Intel Macs.");
      } else if (os === "windows" || os === "linux") {
        var name = os === "windows" ? "Windows" : "Linux";
        dlButton.href = base + (os === "windows" ? "FlatCraft-windows-x64.zip" : "FlatCraft-linux-x64.tar.gz");
        dlLabel.textContent = "Download for " + name + " (x64)";
        setHint(arm
          ? "This looks like an arm64 computer: take the arm64 file from the list instead."
          : "On an arm64 computer? Take the arm64 file from the list.");
      } else if (mobile) {
        setHint("FlatCraft is a desktop app for macOS, Windows and Linux. Pick a file for your computer from the list.");
      }
    };
    show();
    // Chromium can tell the CPU for sure.
    if (navigator.userAgentData && navigator.userAgentData.getHighEntropyValues && (os === "windows" || os === "linux")) {
      navigator.userAgentData.getHighEntropyValues(["architecture"]).then(function (v) {
        arm = v.architecture === "arm";
        show();
      }, function () {});
    }
  }

  // Copy buttons. They stay hidden without JS, the command is still there to select.
  var copyButtons = document.querySelectorAll(".copy-btn[data-copy]");
  var copyStatus = document.getElementById("copy-status");
  for (var c = 0; c < copyButtons.length; c++) {
    (function (btn) {
      var source = document.getElementById(btn.getAttribute("data-copy"));
      if (!source || !navigator.clipboard) return;
      btn.hidden = false;
      btn.addEventListener("click", function () {
        navigator.clipboard.writeText(source.textContent).then(function () {
          btn.classList.add("copied");
          if (copyStatus) copyStatus.textContent = "Copied to the clipboard.";
          setTimeout(function () {
            btn.classList.remove("copied");
            if (copyStatus) copyStatus.textContent = "";
          }, 2000);
        }, function () {
          if (copyStatus) copyStatus.textContent = "Copy did not work. Select the command and copy it by hand.";
        });
      });
    })(copyButtons[c]);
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
