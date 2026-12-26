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

  // Set below once the films are found: starts a playing film again in the
  // new theme.
  var restartFilms = null;

  function apply(choice) {
    if (choice) root.setAttribute("data-theme", choice);
    else root.removeAttribute("data-theme");
    syncPictures(choice);
    syncButton();
    if (restartFilms) restartFilms();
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

  // Films: every animated shot waits on its first frame (an element with
  // data-film shows "<name>-start.png") and plays from the start once the
  // whole picture is on screen. When it has left the screen it goes back to
  // its first frame, so it starts over next time. Each play gets a new blob
  // URL, because a browser keeps running an animation it already knows by
  // its URL. With reduced motion the still of the last frame shows instead,
  // and without JS the first frame stays.
  var motionQuery = window.matchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : null;
  var pictures = [];
  var filmEls = document.querySelectorAll("picture [data-film]");
  for (var f = 0; f < filmEls.length; f++) {
    var pic = filmEls[f].parentNode;
    if (pictures.indexOf(pic) < 0) pictures.push(pic);
  }
  var canPlay =
    pictures.length &&
    "IntersectionObserver" in window &&
    window.fetch &&
    window.URL &&
    URL.createObjectURL;

  if (canPlay) {
    var blobs = {};
    var getBlob = function (url) {
      if (!blobs[url]) {
        blobs[url] = fetch(url).then(function (r) {
          if (!r.ok) throw new Error(url);
          return r.blob();
        });
        blobs[url].catch(function () {
          delete blobs[url];
        });
      }
      return blobs[url];
    };
    // The element whose picture the browser shows in this theme: the dark
    // source or the img.
    var filmEl = function (pic) {
      var want = effective() === "dark" ? "dark" : "light";
      var els = pic.querySelectorAll("[data-film]");
      for (var i = 0; i < els.length; i++) {
        var dark = els[i].getAttribute("data-theme-source") === "dark";
        if (dark === (want === "dark")) return els[i];
      }
      return els[els.length - 1];
    };
    var setUrl = function (el, url) {
      if (el.tagName === "IMG") el.setAttribute("src", url);
      else el.setAttribute("srcset", url);
    };
    var stop = function (pic) {
      pic._filmPlay = (pic._filmPlay || 0) + 1;
      var els = pic.querySelectorAll("[data-film]");
      for (var i = 0; i < els.length; i++) {
        setUrl(els[i], els[i].getAttribute("data-film").replace(/\.webp$/, "-start.png"));
      }
      if (pic._filmUrl) {
        URL.revokeObjectURL(pic._filmUrl);
        pic._filmUrl = null;
      }
    };
    var play = function (pic) {
      stop(pic);
      if (motionQuery && motionQuery.matches) return;
      var token = pic._filmPlay;
      var el = filmEl(pic);
      getBlob(el.getAttribute("data-film")).then(function (blob) {
        if (pic._filmPlay !== token) return;
        var url = URL.createObjectURL(blob);
        pic._filmUrl = url;
        // Decode first, so the swap does not flash an empty frame.
        var probe = new Image();
        probe.src = url;
        var swap = function () {
          if (pic._filmPlay === token) setUrl(el, url);
        };
        if (probe.decode) probe.decode().then(swap, swap);
        else swap();
      }, function () {});
    };
    // The whole picture is in view, or it fills the window when it is
    // taller than the window.
    var whole = function (e) {
      if (!e.isIntersecting) return false;
      if (e.intersectionRatio >= 0.99) return true;
      var view = e.rootBounds ? e.rootBounds.height : window.innerHeight;
      return e.intersectionRect.height >= view * 0.98;
    };
    var steps = [];
    for (var t = 0; t <= 20; t++) steps.push(t / 20);
    steps.push(0.99);
    var observer = new IntersectionObserver(function (entries) {
      for (var i = 0; i < entries.length; i++) {
        var e = entries[i];
        var pic = e.target;
        if (!e.isIntersecting) {
          if (pic._filmOn) {
            pic._filmOn = false;
            stop(pic);
          }
        } else if (!pic._filmOn && whole(e)) {
          pic._filmOn = true;
          play(pic);
        }
      }
    }, { threshold: steps });
    for (var p = 0; p < pictures.length; p++) observer.observe(pictures[p]);
    restartFilms = function () {
      for (var i = 0; i < pictures.length; i++) {
        if (pictures[i]._filmOn) play(pictures[i]);
      }
    };
  }

  // Handwriting: a line is written the first time it is on screen, and the
  // button shows the next try. Without JS, or with reduced motion, the
  // finished line stands there.
  var still = motionQuery && motionQuery.matches;
  var write = function (el) {
    el.classList.remove("waiting", "writing");
    if (motionQuery && motionQuery.matches) return;
    el.getBoundingClientRect(); // starts the animation over
    el.classList.add("writing");
  };
  var handLine = document.getElementById("hand-line");
  var handList = document.getElementById("hand-list");
  if (handLine && handList && "IntersectionObserver" in window && !still) {
    var hands = new IntersectionObserver(function (entries) {
      for (var i = 0; i < entries.length; i++) {
        if (!entries[i].isIntersecting) continue;
        hands.unobserve(entries[i].target);
        if (entries[i].target.classList.contains("waiting")) write(entries[i].target);
      }
    }, { threshold: 0.4 });
    [handLine, handList].forEach(function (el) {
      el.classList.add("waiting");
      hands.observe(el);
    });
  }
  var handAgain = document.getElementById("hand-again");
  if (handLine && handAgain) {
    var tries = handLine.querySelectorAll(".take");
    var now = 0;
    handAgain.parentNode.hidden = false;
    handAgain.addEventListener("click", function () {
      tries[now].classList.add("off");
      now = (now + 1) % tries.length;
      tries[now].classList.remove("off");
      write(handLine);
    });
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
