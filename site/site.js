(function () {
  var root = document.documentElement;
  var KEY = "canopy-theme";
  var lightQuery = window.matchMedia("(prefers-color-scheme: light)");

  function stored() {
    try {
      var value = localStorage.getItem(KEY);
      return value === "dark" || value === "light" ? value : null;
    } catch (error) {
      return null;
    }
  }

  function store(value) {
    try {
      localStorage.setItem(KEY, value);
    } catch (error) {}
  }

  function effective() {
    return root.getAttribute("data-theme") || (lightQuery.matches ? "light" : "dark");
  }

  var initial = stored();
  if (initial) root.setAttribute("data-theme", initial);

  function syncPage() {
    var forced = root.getAttribute("data-theme");
    var theme = effective();
    document.querySelectorAll("source[data-theme-shot]").forEach(function (source) {
      source.media = forced ? (forced === "light" ? "all" : "not all") : "(prefers-color-scheme: light)";
    });
    document.querySelectorAll("[data-theme-toggle]").forEach(function (button) {
      var next = theme === "dark" ? "light" : "dark";
      button.setAttribute("aria-label", "Switch to " + next + " theme");
      var label = button.querySelector(".theme-label");
      if (label) label.textContent = next === "light" ? "Light" : "Dark";
    });
    document.querySelectorAll('meta[name="theme-color"]').forEach(function (meta) {
      meta.content = theme === "dark" ? "#0f0f0f" : "#ffffff";
    });
  }

  function addCopyButtons() {
    document.querySelectorAll("pre[data-copy]").forEach(function (pre) {
      var code = pre.querySelector("code");
      var button = document.createElement("button");
      button.type = "button";
      button.className = "copy";
      button.innerHTML = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="12" rx="2.5"/><path d="M16 8V6.5A2.5 2.5 0 0 0 13.5 4h-7A2.5 2.5 0 0 0 4 6.5v7A2.5 2.5 0 0 0 6.5 16H8"/></svg><span aria-live="polite">Copy</span>';
      var label = button.querySelector("span");
      var timer;
      button.addEventListener("click", function () {
        var text = code.textContent;
        var done = function (word, state) {
          label.textContent = word;
          button.setAttribute("data-state", state);
          clearTimeout(timer);
          timer = setTimeout(function () {
            label.textContent = "Copy";
            button.removeAttribute("data-state");
          }, 1600);
        };
        var fallback = function () {
          var range = document.createRange();
          range.selectNodeContents(code);
          var selection = window.getSelection();
          selection.removeAllRanges();
          selection.addRange(range);
          done("Press Ctrl+C", "manual");
        };
        if (navigator.clipboard && window.isSecureContext) {
          navigator.clipboard.writeText(text).then(function () {
            done("Copied", "done");
          }, fallback);
        } else {
          fallback();
        }
      });
      var wrapper = document.createElement("div");
      wrapper.className = "code";
      pre.parentNode.insertBefore(wrapper, pre);
      wrapper.appendChild(pre);
      wrapper.appendChild(button);
      pre.classList.add("has-copy");
    });
  }

  document.addEventListener("DOMContentLoaded", function () {
    var nightly = document.querySelector("[data-android-nightly]");
    if (nightly) {
      var config = {
        id: "dev.binoui.canopy",
        url: "https://github.com/Binoui/canopy",
        author: "Binoui",
        name: "Canopy",
        additionalSettings: JSON.stringify({
          includePrereleases: true,
          filterReleaseTitlesByRegEx: "^android-nightly-[0-9]+$",
          versionExtractionRegEx: "[0-9]+$",
          installedVersionMatch: "code",
          useVersionCodeAsOSVersion: true
        })
      };
      nightly.href = "obtainium://app/" + encodeURIComponent(JSON.stringify(config));
    }
    document.querySelectorAll("[data-theme-toggle]").forEach(function (button) {
      button.hidden = false;
      button.addEventListener("click", function () {
        var next = effective() === "dark" ? "light" : "dark";
        root.setAttribute("data-theme", next);
        store(next);
        syncPage();
      });
    });
    lightQuery.addEventListener("change", syncPage);
    syncPage();
    addCopyButtons();
  });
})();
