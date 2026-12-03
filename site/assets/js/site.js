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
  // system, not the toggle. So the media of every source is built from two
  // attributes: data-theme-source names its theme ("dark" or "light"; empty
  // means "dark", like the stills), and data-motion="reduce" marks the still
  // shown instead of an animation. A picked theme replaces the system query,
  // the motion part always stays.
  function sourceMedia(s, choice) {
    var theme = s.getAttribute("data-theme-source") === "light" ? "light" : "dark";
    var parts = [];
    if (s.getAttribute("data-motion") === "reduce") parts.push("(prefers-reduced-motion: reduce)");
    if (choice) {
      if (choice !== theme) return "not all";
    } else if (theme === "dark") {
      parts.push("(prefers-color-scheme: dark)");
    }
    return parts.length ? parts.join(" and ") : "all";
  }

  function syncPictures(choice) {
    var sources = document.querySelectorAll("source[data-theme-source]");
    for (var i = 0; i < sources.length; i++) {
      sources[i].setAttribute("media", sourceMedia(sources[i], choice));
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

  // Download buttons: pick the file for this computer. Without JS they point
  // at the platform list, which works on its own.
  var dlButtons = document.querySelectorAll("[data-dl]");
  var dlHint = document.getElementById("dl-hint");
  if (dlButtons.length) {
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
      if (!dlHint) return;
      dlHint.textContent = text;
      dlHint.hidden = !text;
    };
    var setButtons = function (href, label) {
      for (var i = 0; i < dlButtons.length; i++) {
        dlButtons[i].href = href;
        var l = dlButtons[i].querySelector("[data-dl-label]");
        if (l) l.textContent = label;
      }
    };
    var show = function () {
      if (os === "mac") {
        setButtons(base + "FlatCraft-macos-universal.dmg", "Download for macOS");
        setHint("One app for Apple silicon and Intel Macs. Homebrew works too, see below.");
      } else if (os === "windows") {
        setButtons(base + "FlatCraft-windows-x64.zip", "Download for Windows (x64)");
        setHint((arm
          ? "This looks like an arm64 PC: take the arm64 file under Windows instead."
          : "On an arm64 PC? Take the arm64 file under Windows.") +
          " The build is not signed yet, so SmartScreen may warn you: click \"More info\", then \"Run anyway\".");
      } else if (os === "linux") {
        setButtons(base + "FlatCraft-linux-x64.tar.gz", "Download for Linux (x64)");
        setHint(arm
          ? "This looks like an arm64 computer: take the arm64 file under Linux instead."
          : "On an arm64 computer? Take the arm64 file under Linux.");
      } else if (mobile) {
        setHint("FlatCraft is a desktop app. Open this page on your Mac or PC, or pick a file below.");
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

  // Agent setup: put in the path to the app for the visitor's system. Without
  // JS the macOS path stays, and the note under it names the other systems.
  var osButtons = document.querySelectorAll(".os-pick [data-os]");
  if (osButtons.length) {
    var mcpPaths = {
      mac: "/Applications/FlatCraft.app/Contents/MacOS/flatcraft",
      windows: "C:\\Users\\you\\FlatCraft\\flatcraft.exe",
      linux: "/home/you/FlatCraft/flatcraft"
    };
    var mcpNotes = {
      mac: "The path points at the app in Applications.",
      windows: "Change \"you\" to your user name, or use the folder where you extracted FlatCraft.",
      linux: "Change \"you\" to your user name, or use the folder where you extracted FlatCraft."
    };
    var pickOs = function (name) {
      var path = mcpPaths[name];
      var shell = document.querySelectorAll("[data-mcp-path=shell]");
      var json = document.querySelectorAll("[data-mcp-path=json]");
      for (var i = 0; i < shell.length; i++) shell[i].textContent = path;
      // In JSON every backslash is doubled.
      for (var j = 0; j < json.length; j++) json[j].textContent = path.replace(/\\/g, "\\\\");
      var note = document.querySelector("[data-mcp-note]");
      if (note) note.textContent = mcpNotes[name];
      for (var k = 0; k < osButtons.length; k++) {
        osButtons[k].setAttribute("aria-pressed", osButtons[k].getAttribute("data-os") === name ? "true" : "false");
      }
    };
    for (var b = 0; b < osButtons.length; b++) {
      osButtons[b].addEventListener("click", function (e) {
        pickOs(e.currentTarget.getAttribute("data-os"));
      });
    }
    osButtons[0].parentNode.hidden = false;
    var sys = navigator.platform || "";
    var ownOs = /Win/i.test(sys) ? "windows"
      : (/Linux|X11/i.test(sys) && !/Android/i.test(navigator.userAgent || "")) ? "linux" : "mac";
    pickOs(ownOs);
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
