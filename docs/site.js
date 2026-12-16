const localized = [...document.querySelectorAll("[data-en]")].map(el => [el, el.textContent]);
const initialTitle = document.title;
const drawing = document.querySelector("[data-en-alt]");
const initialAlt = drawing.alt;
const toggle = document.querySelector("#lang");
const primary = document.querySelector("#download");
const ua = navigator.userAgent;
const mobile = /Android|iPhone|iPad|iPod|Mobile/i.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const archUnsupported = /aarch64|armv[67]|i[36]86|Win32; x86/i.test(ua);
const platform = mobile || archUnsupported ? null : /Macintosh/i.test(ua) ? "mac" : /Windows/i.test(ua) ? "windows" : /Linux/i.test(ua) ? "linux" : null;
let english = new URLSearchParams(location.search).get("lang") === "en";
function render() {
  document.documentElement.lang = english ? "en" : "zh-CN";
  document.title = english ? "DemuxHUB Bridge · Download for macOS, Windows and Linux" : initialTitle;
  drawing.alt = english ? drawing.dataset.enAlt : initialAlt;
  toggle.querySelector("span").textContent = english ? "中文" : "EN";
  toggle.setAttribute("aria-label", english ? "切换到简体中文" : "Switch to English");
  for (const [element, zh] of localized) element.textContent = english ? element.dataset.en : zh;
  const os = { mac: "macOS", windows: "Windows", linux: "Linux" }[platform];
  primary.href = platform === "linux" ? "#linux" : platform ? document.querySelector(`#${platform} .links a`).href : "#downloads";
  primary.querySelector("span").textContent = platform
    ? (english ? `Download for ${os}` : `下载 ${os} 版`)
    : (english ? "Desktop downloads" : "选择桌面版本");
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
