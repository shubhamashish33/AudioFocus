(() => {
  const SOURCES = {
    spotify: { id: "spotify", label: "Spotify", api: "SMTC" },
    youtube: { id: "youtube", label: "YouTube (Edge)", api: "Hybrid" },
    vlc: { id: "vlc", label: "VLC Media Player", api: "WASAPI" },
  };

  const state = {
    active: true,
    autoResume: true,
    owner: "spotify",
    pausedStack: [],
    apps: {
      spotify: { playing: true, autoPaused: false },
      youtube: { playing: false, autoPaused: false },
      vlc: { playing: false, autoPaused: false },
    },
  };

  const simActiveToggle = document.getElementById("simActiveToggle");
  const simResumeToggle = document.getElementById("simResumeToggle");
  const simOwnerEl = document.getElementById("simOwner");
  const simLogList = document.getElementById("simLogList");
  const sourceRows = document.querySelectorAll(".source-row[data-source]");

  function timestamp() {
    const d = new Date();
    return [d.getHours(), d.getMinutes(), d.getSeconds()]
      .map((n) => String(n).padStart(2, "0"))
      .join(":");
  }

  function logEvent(command, detail, tone = "") {
    if (!simLogList) return;
    const li = document.createElement("li");
    li.className = "sim-log__item";

    const time = document.createElement("span");
    time.className = "sim-log__time";
    time.textContent = timestamp();

    const body = document.createElement("span");
    const cmd = document.createElement("span");
    cmd.className = tone ? `sim-log__cmd sim-log__cmd--${tone}` : "sim-log__cmd";
    cmd.textContent = command;

    body.appendChild(cmd);
    if (detail) {
      body.appendChild(document.createTextNode(` ${detail}`));
    }

    li.appendChild(time);
    li.appendChild(body);
    simLogList.prepend(li);

    while (simLogList.children.length > 6) {
      simLogList.removeChild(simLogList.lastChild);
    }
  }

  function pauseCommandFor(sourceId) {
    return sourceId === "vlc" ? "WM_APPCOMMAND" : "TryPauseAsync";
  }

  function render() {
    sourceRows.forEach((row) => {
      const id = row.dataset.source;
      const app = state.apps[id];
      const statusEl = row.querySelector('[data-role="status"]');
      const btn = row.querySelector('[data-action="toggle"]');

      row.classList.toggle("is-playing", app.playing);
      row.classList.toggle("is-auto-paused", !app.playing && app.autoPaused);

      if (app.playing) {
        if (state.active && state.owner === id) {
          statusEl.textContent = "Playing · Focus Owner";
        } else if (!state.active) {
          statusEl.textContent = "Playing · Unmanaged";
        } else {
          statusEl.textContent = "Playing";
        }
        btn.textContent = "Pause";
        btn.setAttribute("aria-label", `Pause ${SOURCES[id].label}`);
      } else if (app.autoPaused) {
        statusEl.textContent = "Auto-paused by AudioFocus";
        btn.textContent = "Play";
        btn.setAttribute("aria-label", `Play ${SOURCES[id].label}`);
      } else {
        statusEl.textContent = "Idle";
        btn.textContent = "Play";
        btn.setAttribute("aria-label", `Play ${SOURCES[id].label}`);
      }
    });

    if (simOwnerEl) {
      if (!state.active) {
        simOwnerEl.textContent = "mode: bypassed";
      } else if (state.owner) {
        simOwnerEl.textContent = `owner: ${state.owner}`;
      } else {
        simOwnerEl.textContent = "owner: none";
      }
    }

    if (simActiveToggle) {
      simActiveToggle.classList.toggle("is-on", state.active);
      simActiveToggle.setAttribute("aria-pressed", String(state.active));
    }
    if (simResumeToggle) {
      simResumeToggle.classList.toggle("is-on", state.autoResume);
      simResumeToggle.setAttribute("aria-pressed", String(state.autoResume));
    }
  }

  function handlePlay(id) {
    const app = state.apps[id];
    app.playing = true;
    app.autoPaused = false;
    state.pausedStack = state.pausedStack.filter((item) => item !== id);

    if (!state.active) {
      logEvent("Noop", `(${id} started; coordination disabled)`, "warn");
      render();
      return;
    }

    const prevOwner = state.owner;
    if (prevOwner && prevOwner !== id && state.apps[prevOwner].playing) {
      state.apps[prevOwner].playing = false;
      state.apps[prevOwner].autoPaused = true;
      state.pausedStack = state.pausedStack.filter((item) => item !== prevOwner);
      state.pausedStack.push(prevOwner);
      state.owner = id;
      logEvent("Switch", `${prevOwner} -> ${id} (${pauseCommandFor(prevOwner)})`);
    } else {
      state.owner = id;
      logEvent("Promote", `${id} acquired focus`);
    }

    render();
  }

  function handlePause(id) {
    const app = state.apps[id];
    app.playing = false;
    app.autoPaused = false;
    state.pausedStack = state.pausedStack.filter((item) => item !== id);

    if (!state.active) {
      logEvent("Noop", `(${id} paused; coordination disabled)`, "warn");
      render();
      return;
    }

    if (state.owner === id) {
      const candidate = state.autoResume ? state.pausedStack.pop() : null;
      if (candidate && state.apps[candidate]) {
        state.apps[candidate].playing = true;
        state.apps[candidate].autoPaused = false;
        state.owner = candidate;
        logEvent("AutoResume", `${id} stopped -> resuming ${candidate}`, "resume");
      } else {
        const anotherPlaying = Object.keys(state.apps).find((k) => state.apps[k].playing) || null;
        state.owner = anotherPlaying;
        logEvent("Release", `${id} released focus`);
      }
    }

    render();
  }

  sourceRows.forEach((row) => {
    const btn = row.querySelector('[data-action="toggle"]');
    if (!btn) return;
    btn.addEventListener("click", () => {
      const id = btn.dataset.source;
      if (state.apps[id].playing) {
        handlePause(id);
      } else {
        handlePlay(id);
      }
    });
  });

  if (simActiveToggle) {
    simActiveToggle.addEventListener("click", () => {
      state.active = !state.active;
      if (state.active) {
        const playingIds = Object.keys(state.apps).filter((k) => state.apps[k].playing);
        if (playingIds.length > 0) {
          const keep = playingIds[playingIds.length - 1];
          state.owner = keep;
          playingIds.slice(0, -1).forEach((other) => {
            state.apps[other].playing = false;
            state.apps[other].autoPaused = true;
            state.pausedStack.push(other);
          });
        }
        logEvent("Tray", "Active enabled — coordination resumed", "resume");
      } else {
        logEvent("Tray", "Active disabled — apps play freely", "warn");
      }
      render();
    });
  }

  if (simResumeToggle) {
    simResumeToggle.addEventListener("click", () => {
      state.autoResume = !state.autoResume;
      logEvent(
        "Tray",
        `Auto-Resume ${state.autoResume ? "enabled" : "disabled"}`,
        state.autoResume ? "resume" : "warn"
      );
      render();
    });
  }

  // Copy build command button
  const copyBtn = document.getElementById("copyBuildBtn");
  if (copyBtn) {
    copyBtn.addEventListener("click", async () => {
      const text = copyBtn.dataset.copy || "";
      try {
        await navigator.clipboard.writeText(text);
        copyBtn.textContent = "Copied!";
        copyBtn.classList.add("is-copied");
        setTimeout(() => {
          copyBtn.textContent = "Copy";
          copyBtn.classList.remove("is-copied");
        }, 1800);
      } catch {
        copyBtn.textContent = "Copy failed";
        setTimeout(() => {
          copyBtn.textContent = "Copy";
        }, 1800);
      }
    });
  }

  // Initial seed logs
  logEvent("Promote", "spotify acquired focus (SMTC)");
  logEvent("Ready", "SMTC + WASAPI listeners online");
  render();
})();
