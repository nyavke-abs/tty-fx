(() => {
  const DEMOS = {
    text: {
      src: "assets/text.gif",
      width: 716,
      height: 316,
      alt: "tty-fx text waves demo running in a terminal",
      cmd: 'tty-fx text waves "nyavke"',
      caption: "Looping terminal text animations rendered in 2x4 Braille from system TrueType fonts."
    },
    echotype: {
      src: "assets/echotype.gif",
      width: 716,
      height: 336,
      alt: "tty-fx echotype live karaoke lyrics demo",
      cmd: "tty-fx echotype",
      caption: "Reads active Linux MPRIS2 players over D-Bus and fetches synced lyrics from lrclib.net."
    },
    clock: {
      src: "assets/clock.gif",
      width: 716,
      height: 296,
      alt: "tty-fx digital Braille clock demo",
      cmd: "tty-fx clock -t nord",
      caption: "Fixed-width Braille digit slots with a locale-aware date line underneath."
    },
    scenes: {
      src: "assets/scenes.gif",
      width: 716,
      height: 356,
      alt: "tty-fx rotating 3D donut ASCII scene",
      cmd: "tty-fx donut",
      caption: "Nine built-in procedural animations: fire, plasma, waves, rain, snow, matrix, stars, donut, cube."
    }
  };

  // Exact RGB stops from src/palette.rs
  const PALETTES = {
    native: [[72, 82, 99], [116, 128, 148], [176, 185, 200], [237, 240, 247]],
    gruvbox: [[40, 40, 40], [204, 36, 29], [215, 153, 33], [250, 189, 47], [251, 241, 199]],
    catppuccin: [[30, 30, 46], [137, 180, 250], [203, 166, 247], [245, 194, 231], [205, 214, 244]],
    nord: [[46, 52, 64], [94, 129, 172], [129, 161, 193], [136, 192, 208], [236, 239, 244]],
    amber: [[24, 10, 0], [122, 56, 0], [217, 119, 6], [251, 191, 36], [254, 243, 199]],
    phosphor: [[0, 18, 0], [0, 92, 26], [0, 179, 54], [51, 255, 102], [204, 255, 221]],
    fire: [[0, 0, 0], [122, 12, 0], [217, 56, 0], [255, 140, 0], [255, 221, 85], [255, 255, 255]],
    ocean: [[5, 19, 36], [10, 61, 98], [30, 136, 229], [77, 208, 225], [224, 247, 250]]
  };

  const MODE_COMMANDS = {
    audio: "tty-fx audio",
    clock: "tty-fx clock",
    text: 'tty-fx text waves "tty-fx"',
    echotype: "tty-fx echotype",
    fire: "tty-fx fire"
  };

  function samplePalette(name, t) {
    const stops = PALETTES[name] || PALETTES.native;
    const clamped = Math.max(0, Math.min(1, t));
    const scaled = clamped * (stops.length - 1);
    const i = Math.min(Math.floor(scaled), stops.length - 2);
    const frac = scaled - i;
    const a = stops[i];
    const b = stops[i + 1];
    const r = Math.round(a[0] + (b[0] - a[0]) * frac);
    const g = Math.round(a[1] + (b[1] - a[1]) * frac);
    const bl = Math.round(a[2] + (b[2] - a[2]) * frac);
    return `rgb(${r}, ${g}, ${bl})`;
  }

  // Copy buttons
  function bindCopyButtons() {
    document.querySelectorAll(".copy-btn").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const text = btn.getAttribute("data-copy") || "";
        const label = btn.querySelector(".copy-label");
        if (!text) return;
        try {
          await navigator.clipboard.writeText(text);
          btn.classList.add("is-copied");
          if (label) label.textContent = "Copied";
          window.setTimeout(() => {
            btn.classList.remove("is-copied");
            if (label) label.textContent = "Copy";
          }, 1400);
        } catch {
          if (label) label.textContent = "Select text";
        }
      });
    });
  }

  // Hero stage switcher
  const stageTabs = document.querySelectorAll(".stage-tab");
  const stageImg = document.getElementById("stage-img");
  const stageCmd = document.getElementById("stage-cmd");
  const stageCopy = document.getElementById("stage-copy");
  const stageCaption = document.getElementById("stage-caption");

  stageTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const key = tab.getAttribute("data-demo");
      const demo = DEMOS[key];
      if (!demo) return;
      stageTabs.forEach((other) => {
        const active = other === tab;
        other.classList.toggle("is-active", active);
        other.setAttribute("aria-selected", active ? "true" : "false");
      });
      if (stageImg) {
        stageImg.src = demo.src;
        stageImg.width = demo.width;
        stageImg.height = demo.height;
        stageImg.alt = demo.alt;
      }
      if (stageCmd) {
        stageCmd.innerHTML = `<span class="cmd-prompt" aria-hidden="true">$</span> ${demo.cmd}`;
      }
      if (stageCopy) {
        stageCopy.setAttribute("data-copy", demo.cmd);
      }
      if (stageCaption) {
        stageCaption.textContent = demo.caption;
      }
    });
  });

  // Theme explorer + audio preview tint
  let currentTheme = "native";
  let currentCmdMode = "audio";
  let currentAudioStyle = "dots";

  const themeChips = document.querySelectorAll(".theme-chip");
  const modeMiniTabs = document.querySelectorAll("[data-cmd-mode]");
  const themeRamp = document.getElementById("theme-ramp");
  const themeCmd = document.getElementById("theme-cmd");
  const themeCopy = document.getElementById("theme-copy");

  function renderThemePreview() {
    const base = MODE_COMMANDS[currentCmdMode] || "tty-fx audio";
    const fullCmd = currentTheme === "native" ? base : `${base} -t ${currentTheme}`;

    if (themeCmd) {
      themeCmd.innerHTML = `<span class="cmd-prompt" aria-hidden="true">$</span> ${fullCmd}`;
    }
    if (themeCopy) {
      themeCopy.setAttribute("data-copy", fullCmd);
    }

    if (themeRamp) {
      const chars = " ░▒▓█";
      const braille = "⠀⠁⠃⠇⠏⠟⠿⣿";
      const cols = 38;
      const lines = [
        { label: "ascii   ", set: " .:-=+*#%@" },
        { label: "blocks  ", set: chars },
        { label: "braille ", set: braille }
      ];
      themeRamp.innerHTML = lines
        .map((row) => {
          let spans = `<span style="color:var(--ink-muted)">${row.label}</span>`;
          for (let i = 0; i < cols; i++) {
            const t = i / (cols - 1);
            const ch = row.set[Math.min(row.set.length - 1, Math.floor(t * row.set.length))];
            spans += `<span style="color:${samplePalette(currentTheme, t)}">${ch}</span>`;
          }
          return spans;
        })
        .join("\n");
    }
  }

  themeChips.forEach((chip) => {
    chip.addEventListener("click", () => {
      currentTheme = chip.getAttribute("data-theme") || "native";
      themeChips.forEach((other) => {
        const active = other === chip;
        other.classList.toggle("is-active", active);
        other.setAttribute("aria-checked", active ? "true" : "false");
      });
      renderThemePreview();
      renderAudioFrame(audioPhase);
    });
  });

  modeMiniTabs.forEach((btn) => {
    btn.addEventListener("click", () => {
      currentCmdMode = btn.getAttribute("data-cmd-mode") || "audio";
      modeMiniTabs.forEach((other) => {
        other.classList.toggle("is-active", other === btn);
      });
      renderThemePreview();
    });
  });

  // Simulated FFT audio bar preview (honors prefers-reduced-motion)
  const audioCanvas = document.getElementById("audio-canvas");
  const audioButtons = document.querySelectorAll("[data-audio-style]");
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  let audioPhase = 1.2;

  function renderAudioFrame(phase) {
    if (!audioCanvas) return;
    const bars = 26;
    const rows = 8;
    const levels = [];
    for (let i = 0; i < bars; i++) {
      const freq = i / bars;
      const bass = Math.exp(-freq * 3.2) * (0.55 + 0.42 * Math.sin(phase * 1.9 + i * 0.45));
      const mid = Math.exp(-Math.pow((freq - 0.42) * 4.5, 2)) * (0.45 + 0.4 * Math.cos(phase * 2.7 - i * 0.6));
      const treble = Math.exp(-Math.pow((freq - 0.78) * 5.2, 2)) * (0.3 + 0.35 * Math.sin(phase * 3.8 + i * 0.9));
      levels.push(Math.max(0.08, Math.min(1, bass + mid + treble)));
    }

    const out = [];
    const activeTheme = currentTheme === "native" ? "ocean" : currentTheme;

    for (let r = rows - 1; r >= 0; r--) {
      let line = "";
      for (let b = 0; b < bars; b++) {
        const h = levels[b] * rows;
        const fill = Math.max(0, Math.min(1, h - r));
        const t = (r + 0.5) / rows;
        const color = samplePalette(activeTheme, 0.25 + t * 0.75);
        let glyph = " ";

        if (currentAudioStyle === "dots") {
          if (fill >= 0.75) glyph = "⣿";
          else if (fill >= 0.5) glyph = "⣶";
          else if (fill >= 0.25) glyph = "⣤";
          else if (fill > 0.05) glyph = "⣀";
        } else if (currentAudioStyle === "thin") {
          if (fill >= 0.75) glyph = "⡇";
          else if (fill >= 0.5) glyph = "⡆";
          else if (fill >= 0.25) glyph = "⡄";
          else if (fill > 0.05) glyph = "⡀";
        } else if (currentAudioStyle === "mirror") {
          const dist = Math.abs(r - (rows - 1) / 2) / (rows / 2);
          glyph = levels[b] > dist ? "⣿" : " ";
        } else {
          if (fill >= 0.75) glyph = "█";
          else if (fill >= 0.5) glyph = "▆";
          else if (fill >= 0.25) glyph = "▄";
          else if (fill > 0.05) glyph = "▂";
        }

        if (glyph === " ") {
          line += "  ";
        } else {
          line += `<span style="color:${color}">${glyph}</span> `;
        }
      }
      out.push(line);
    }
    audioCanvas.innerHTML = out.join("\n");
  }

  audioButtons.forEach((btn) => {
    btn.addEventListener("click", () => {
      currentAudioStyle = btn.getAttribute("data-audio-style") || "dots";
      audioButtons.forEach((other) => {
        other.classList.toggle("is-active", other === btn);
      });
      renderAudioFrame(audioPhase);
    });
  });

  bindCopyButtons();
  renderThemePreview();
  renderAudioFrame(audioPhase);

  if (!reducedMotion && audioCanvas) {
    let last = 0;
    function tick(now) {
      if (now - last > 85) {
        audioPhase += 0.14;
        renderAudioFrame(audioPhase);
        last = now;
      }
      window.requestAnimationFrame(tick);
    }
    window.requestAnimationFrame(tick);
  }
})();
