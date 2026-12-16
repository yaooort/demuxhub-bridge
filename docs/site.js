const localized = [...document.querySelectorAll("[data-en]")].map(el => [el, el.textContent]);
const initialTitle = document.title;
const drawing = document.querySelector("[data-en-alt]");
const initialAlt = drawing.alt;
const toggle = document.querySelector("#lang");
const primary = document.querySelector("#download");
const ua = navigator.userAgent;
const mobile = /Android|iPhone|iPad|iPod|Mobile/i.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const unsupported = /armv[67]|i[36]86|Win32; x86/i.test(ua);
const platform = mobile || unsupported ? null : /Macintosh/i.test(ua) ? "mac" : /Windows/i.test(ua) ? "windows" : /Linux/i.test(ua) ? "linux" : null;
let english = new URLSearchParams(location.search).get("lang") === "en";
let arch = null;

async function detectArch() {
  // A reduced user agent can say x64 on ARM hardware. Don't rely on that string.
  if (/\b(arm64|aarch64)\b/i.test(ua)) return "arm64";
  try {
    const hints = await navigator.userAgentData?.getHighEntropyValues(["architecture", "bitness"]);
    if (hints?.bitness === "64") {
      if (hints.architecture === "arm") return "arm64";
      if (hints.architecture === "x86") return "x64";
    }
  } catch {
    // Users can decline client hints. Keep the architecture chooser available.
  }
  return null;
}

function render() {
  document.documentElement.lang = english ? "en" : "zh-CN";
  document.title = english ? "DemuxHUB Bridge · Download for macOS, Windows and Linux" : initialTitle;
  drawing.alt = english ? drawing.dataset.enAlt : initialAlt;
  toggle.querySelector("span").textContent = english ? "中文" : "EN";
  toggle.setAttribute("aria-label", english ? "切换到简体中文" : "Switch to English");
  for (const [element, zh] of localized) element.textContent = english ? element.dataset.en : zh;

  const os = { mac: "macOS", windows: "Windows", linux: "Linux" }[platform];
  const row = arch && document.getElementById(`${platform}-${arch}`);
  row?.classList.add("recommended");
  const direct = platform === "mac" ? document.querySelector("#mac .links a")
    : platform === "windows" && row ? row.querySelector("a") : null;
  primary.href = direct?.href || (row ? "#" + row.id : "#" + (platform || "downloads"));
  const target = os + (arch ? (arch === "arm64" ? " ARM64" : " x64") : "");
  primary.querySelector("span").textContent = !os ? (english ? "Desktop downloads" : "选择桌面版本")
    : direct ? (english ? `Download for ${target}` : `下载 ${target}`)
    : (english ? `${target} downloads` : `选择 ${target} 版本`);
}

toggle.addEventListener("click", () => {
  english = !english;
  const next = new URL(location.href);
  if (english) next.searchParams.set("lang", "en");
  else next.searchParams.delete("lang");
  history.replaceState({}, "", next);
  render();
});
render();
if (platform === "windows" || platform === "linux") {
  detectArch().then(result => {
    arch = result;
    render();
  });
}
