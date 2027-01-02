// W8CPT-SpaceOdyssey950: the strip at the top of every page: Dirk, and W8CPT-SatTrakR in both app stores.
// One file for every page, so a store link changes in one place.
const PLAY = "https://play.google.com/store/apps/details?id=com.w8cpt.sattrakr";
const APPLE = "https://apps.apple.com/us/app/sattrakr/id6841144344";

const css = `
.apps { display:flex; align-items:center; gap:12px; flex-wrap:wrap; justify-content:center;
  background:#0f1a14; border-bottom:1px solid #1f3a2a; padding:8px 14px; font:600 15px/1.3 system-ui, "Segoe UI", sans-serif; }
.apps img { width:40px; height:40px; border-radius:50%; border:2px solid #3ddc84; object-fit:cover; }
.apps .t { color:#f2f2f2; } .apps .t b { color:#3ddc84; }
.apps a { display:inline-flex; align-items:center; gap:6px; text-decoration:none; color:#000; background:#3ddc84;
  border-radius:8px; padding:6px 12px; font-weight:700; }
.apps a.ios { background:#f2f2f2; }
`;

const s = document.createElement("style");
s.textContent = css;
document.head.appendChild(s);

const bar = document.createElement("div");
bar.className = "apps";
bar.innerHTML = `<img src="dirk-face.jpg" alt="Dirk the alien">
  <span class="t">Check out the <b>W8CPT-SatTrakR</b> app</span>
  <a href="${PLAY}" target="_blank" rel="noopener">▶ Google Play</a>
  <a class="ios" href="${APPLE}" target="_blank" rel="noopener">App Store</a>`;
document.body.prepend(bar);
