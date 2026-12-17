/* =====================================
   SPLASH SEQUENCE
===================================== */

const splash = document.getElementById("splash");
const splashWord = document.getElementById("splashWord");
const app = document.getElementById("app");

const wait = (ms) => new Promise(resolve => setTimeout(resolve, ms));

function waitForAnimation(element, animationName, fallbackDuration) {
  return new Promise(resolve => {
    let finished = false;

    const finish = () => {
      if (finished) return;
      finished = true;
      element.removeEventListener("animationend", onEnd);
      resolve();
    };

    const onEnd = (event) => {
      if (event.animationName === animationName) finish();
    };

    element.addEventListener("animationend", onEnd);
    setTimeout(finish, fallbackDuration);
  });
}

async function startSplash() {
  // Allow the crystal formation animation to complete.
  await wait(1750);

  // Reveal OBSIDIAN only after the crystal has formed.
  splashWord.classList.add("visible");

  // Wait for the word reveal animation to finish.
  await waitForAnimation(splashWord, "wordReveal", 1000);

  // Exact requested pause after the logo animation.
  await wait(500);

  // Transition into the main application.
  splash.classList.add("is-leaving");
  app.classList.add("ready");

  setTimeout(() => {
    splash.remove();
  }, 700);
}

window.addEventListener("load", startSplash);


/* =====================================
   NAVIGATION
===================================== */

const navButtons = document.querySelectorAll(".nav-button");
const pages = document.querySelectorAll(".page");

function showPage(pageName) {
  const target = document.getElementById("page-" + pageName);
  if (!target) return;

  navButtons.forEach(button => {
    button.classList.toggle("active", button.dataset.page === pageName);
  });

  pages.forEach(page => {
    page.classList.toggle("active", page === target);
  });

  window.scrollTo({
    top: 0,
    behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches
      ? "auto"
      : "smooth"
  });

  setTimeout(observeRevealElements, 30);
}

navButtons.forEach(button => {
  button.addEventListener("click", () => {
    showPage(button.dataset.page);
  });
});

document.querySelectorAll("[data-page-link]").forEach(button => {
  button.addEventListener("click", () => {
    showPage(button.dataset.pageLink);
  });
});


/* =====================================
   SETTINGS NAVIGATION
===================================== */

const settingsTabs = document.querySelectorAll(".settings-tab");
const settingsPanels = document.querySelectorAll(".settings-panel");

settingsTabs.forEach(tab => {
  tab.addEventListener("click", () => {
    const name = tab.dataset.settings;

    settingsTabs.forEach(item => {
      item.classList.toggle("active", item === tab);
    });

    settingsPanels.forEach(panel => {
      panel.classList.toggle("active", panel.id === "settings-" + name);
    });
  });
});


/* =====================================
   TOGGLES
===================================== */

document.querySelectorAll(".toggle").forEach(toggle => {
  toggle.addEventListener("click", () => {
    toggle.classList.toggle("on");
  });
});


/* =====================================
   TOAST NOTIFICATIONS
===================================== */

const toast = document.getElementById("toast");
let toastTimeout;

function showToast(message) {
  toast.textContent = message;
  toast.classList.add("show");

  clearTimeout(toastTimeout);

  toastTimeout = setTimeout(() => {
    toast.classList.remove("show");
  }, 2600);
}

document.querySelectorAll("[data-demo-action]").forEach(button => {
  button.addEventListener("click", () => {
    showToast(button.dataset.demoAction + " requires the native OBSIDIAN launcher.");
  });
});


/* =====================================
   SETUP STATE + PLAY BUTTON
===================================== */

let setupComplete = false;

const mainPlayBtn = document.getElementById("mainPlayBtn");
const playBtnHint = document.getElementById("playBtnHint");
const gamePathInput = document.getElementById("gamePath");
const gamePathDisplay = document.getElementById("gamePathDisplay");
const setupPathStatus = document.getElementById("setupPathStatus");

function updatePlayButtonState() {
  if (setupComplete) {
    mainPlayBtn.textContent = "Play";
    playBtnHint.textContent = "Ready to launch (preview mode).";
    playBtnHint.style.color = "var(--green)";
  } else {
    mainPlayBtn.textContent = "Play";
    playBtnHint.textContent = "Setup is incomplete. Open Setup to continue.";
    playBtnHint.style.color = "var(--muted)";
  }
}

mainPlayBtn.addEventListener("click", () => {
  if (!setupComplete) {
    showPage("setup");
    showToast("Complete setup before launching.");
    return;
  }
  showToast("Launch requires the native OBSIDIAN launcher.");
});

document.getElementById("saveGamePath").addEventListener("click", () => {
  const value = gamePathInput.value.trim();

  if (!value) {
    showToast("Enter a game directory first.");
    return;
  }

  gamePathDisplay.textContent = value;
  setupPathStatus.textContent = "Configured";
  setupPathStatus.className = "status good";
  setupComplete = true;
  updatePlayButtonState();
  showToast("Path saved for this browser session.");
});

updatePlayButtonState();


/* =====================================
   LIVE TELEMETRY SIDEBAR
===================================== */

const telemetrySidebar = document.getElementById("telemetrySidebar");
const telemetryOverlay = document.getElementById("telemetryOverlay");

function openTelemetry() {
  telemetrySidebar.classList.add("open");
  telemetryOverlay.classList.add("open");
  telemetrySidebar.setAttribute("aria-hidden", "false");
}

function closeTelemetry() {
  telemetrySidebar.classList.remove("open");
  telemetryOverlay.classList.remove("open");
  telemetrySidebar.setAttribute("aria-hidden", "true");
}

document.getElementById("openTelemetry").addEventListener("click", openTelemetry);
document.getElementById("closeTelemetry").addEventListener("click", closeTelemetry);
telemetryOverlay.addEventListener("click", closeTelemetry);

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") closeTelemetry();
});


/* =====================================
   PIPELINE PREVIEW (demo numbers)
===================================== */

const pipelineCount = document.getElementById("pipelineCount");
const pipelineBar = document.getElementById("pipelineBar");
const pipelineEta = document.getElementById("pipelineEta");
const pipelineStatus = document.getElementById("pipelineStatus");

document.getElementById("startPipeline").addEventListener("click", () => {
  // Demo simulation only
  let loaded = 0;
  const total = 128;
  pipelineStatus.textContent = "Loading";
  pipelineStatus.className = "status warning";
  pipelineEta.textContent = "ETA ~2 min";

  const timer = setInterval(() => {
    loaded += Math.floor(Math.random() * 7) + 3;
    if (loaded >= total) {
      loaded = total;
      clearInterval(timer);
      pipelineStatus.textContent = "Ready";
      pipelineStatus.className = "status good";
      pipelineEta.textContent = "Complete";
      showToast("Pipeline preload finished (demo).");
    }
    const pct = Math.round((loaded / total) * 100);
    pipelineCount.textContent = loaded + " / " + total + " identified";
    pipelineBar.style.setProperty("--value", pct + "%");
  }, 280);
});


/* =====================================
   UPDATES PAGE
===================================== */

const checkUpdateBtn = document.getElementById("checkUpdateBtn");
const installUpdateBtn = document.getElementById("installUpdateBtn");
const updateTitle = document.getElementById("updateTitle");
const updateSubtitle = document.getElementById("updateSubtitle");
const updateBadge = document.getElementById("updateBadge");
const availableStatus = document.getElementById("availableStatus");
const availableDesc = document.getElementById("availableDesc");
const lastCheckLabel = document.getElementById("lastCheckLabel");
const updateChangelog = document.getElementById("updateChangelog");

let updateAvailable = false;

checkUpdateBtn.addEventListener("click", () => {
  checkUpdateBtn.disabled = true;
  checkUpdateBtn.textContent = "Checking…";
  showToast("Checking for updates…");

  setTimeout(() => {
    const now = new Date();
    const timeStr = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    lastCheckLabel.textContent = timeStr;

    // Demo: randomly find or not find an update
    updateAvailable = Math.random() > 0.4;

    if (updateAvailable) {
      updateTitle.textContent = "Update available";
      updateSubtitle.textContent = "Version 0.1.1 is ready · Checked just now";
      updateBadge.textContent = "Update";
      updateBadge.className = "status warning";
      availableStatus.textContent = "0.1.1";
      availableStatus.className = "status good";
      availableDesc.textContent = "A new preview build is available. Install to apply UI and diagnostic improvements.";
      installUpdateBtn.disabled = false;

      updateChangelog.insertAdjacentHTML("afterbegin", `
        <div class="update-changelog-item">
          <span class="tag">0.1.1</span>
          Play page redesign · Live telemetry sidebar · Updates page
        </div>
      `);

      showToast("Update 0.1.1 found.");
    } else {
      updateTitle.textContent = "You are up to date";
      updateSubtitle.textContent = "Current version 0.1.0 · Checked just now";
      updateBadge.textContent = "Current";
      updateBadge.className = "status good";
      availableStatus.textContent = "None";
      availableStatus.className = "status neutral";
      availableDesc.textContent = "No newer version detected.";
      installUpdateBtn.disabled = true;
      showToast("No updates available.");
    }

    checkUpdateBtn.disabled = false;
    checkUpdateBtn.textContent = "Check for updates";
  }, 1400);
});

installUpdateBtn.addEventListener("click", () => {
  if (!updateAvailable) return;
  showToast("Install requires the native OBSIDIAN launcher.");
});


/* =====================================
   CONSOLE
===================================== */

const consoleContent = document.getElementById("consoleContent");

document.getElementById("clearConsole").addEventListener("click", () => {
  consoleContent.innerHTML = "";
  showToast("Console cleared.");
});

function escapeHTML(value) {
  return String(value).replace(/[&<>"']/g, character => ({
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#039;"
  })[character]);
}

document.getElementById("exportLogs").addEventListener("click", () => {
  const lines = [...consoleContent.querySelectorAll(".log-line")]
    .map(line => line.innerText)
    .join("\n");

  const blob = new Blob([lines], { type: "text/plain" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");

  anchor.href = url;
  anchor.download = "obsidian-preview-logs.txt";
  anchor.click();

  URL.revokeObjectURL(url);
  showToast("Log export created.");
});


/* =====================================
   RESET SETTINGS
===================================== */

document.getElementById("resetSettings").addEventListener("click", () => {
  const confirmed = confirm("Reset preview settings to their default state?");

  if (!confirmed) return;

  document.querySelectorAll(".toggle").forEach(toggle => {
    toggle.classList.remove("on");
  });

  showToast("Preview settings reset.");
});


/* =====================================
   SCROLL REVEAL
===================================== */

let revealObserver;

function observeRevealElements() {
  if (revealObserver) revealObserver.disconnect();

  const activePage = document.querySelector(".page.active");
  if (!activePage) return;

  const elements = activePage.querySelectorAll(".reveal");

  if (!("IntersectionObserver" in window)) {
    elements.forEach(element => element.classList.add("in-view"));
    return;
  }

  revealObserver = new IntersectionObserver((entries, observer) => {
    entries.forEach(entry => {
      if (entry.isIntersecting) {
        entry.target.classList.add("in-view");
        observer.unobserve(entry.target);
      }
    });
  }, {
    threshold: 0.08,
    rootMargin: "0px 0px -35px 0px"
  });

  elements.forEach((element, index) => {
    element.style.setProperty("--delay", Math.min(index % 4, 3) * 45 + "ms");
    revealObserver.observe(element);
  });
}

observeRevealElements();


/* =====================================
   SCROLL PROGRESS
===================================== */

const scrollProgress = document.getElementById("scrollProgress");

let scrollTicking = false;

window.addEventListener("scroll", () => {
  if (scrollTicking) return;

  scrollTicking = true;

  requestAnimationFrame(() => {
    const scrollable = document.documentElement.scrollHeight - window.innerHeight;
    const progress = scrollable > 0
      ? (window.scrollY / scrollable) * 100
      : 0;

    scrollProgress.style.width = progress + "%";
    scrollTicking = false;
  });
}, { passive: true });


/* =====================================
   INITIALIZATION
===================================== */

document.addEventListener("DOMContentLoaded", () => {
  observeRevealElements();
});
