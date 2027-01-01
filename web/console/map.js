// SpaceOdyssey950 Console: the map (the checked satellites now, their ground tracks, your station, the radio's GPS and
// waypoints) and the next passes over your grid. Orbits by satellite.js (SGP4), the map by Leaflet over an offline
// world outline (vendor/world.json), so it needs no map server.
/* global L, satellite */

const R_EARTH = 6378.137;
const RAD = Math.PI / 180;

// Maidenhead grid square (4 or 6 characters) to the middle of the square: [lat, lon].
export function gridToLatLon(g) {
  g = (g || "").trim().toUpperCase();
  if (!/^[A-R]{2}[0-9]{2}([A-X]{2})?$/.test(g)) return null;
  let lon = (g.charCodeAt(0) - 65) * 20 - 180 + Number(g[2]) * 2;
  let lat = (g.charCodeAt(1) - 65) * 10 - 90 + Number(g[3]);
  if (g.length === 6) {
    lon += (g.charCodeAt(4) - 65) * (5 / 60) + 2.5 / 60;
    lat += (g.charCodeAt(5) - 65) * (2.5 / 60) + 1.25 / 60;
  } else { lon += 1; lat += 0.5; }
  return [lat, lon];
}

// The TLE's epoch in seconds since 2000 (from line 1).
function satrecEpoch(s) {
  const r = satrecOf(s);
  return (r.jdsatepoch + (r.jdsatepochF || 0) - 2451544.5) * 86400;
}

const satrecOf = (s) => (s._satrec ??= satellite.twoline2satrec(s.tle.l1, s.tle.l2));

// Where a satellite is at `date`: {lat, lon, alt km} or null.
export function where(s, date) {
  const pv = satellite.propagate(satrecOf(s), date);
  if (!pv || !pv.position) return null;
  const gd = satellite.eciToGeodetic(pv.position, satellite.gstime(date));
  return { lat: satellite.degreesLat(gd.latitude), lon: satellite.degreesLong(gd.longitude), alt: gd.height, eci: pv.position, gmst: satellite.gstime(date) };
}

function elevation(s, date, obs) {
  const p = where(s, date);
  if (!p) return -90;
  const look = satellite.ecfToLookAngles(obs, satellite.eciToEcf(p.eci, p.gmst));
  return look.elevation / RAD;
}

function azimuth(s, date, obs) {
  const p = where(s, date);
  return p ? satellite.ecfToLookAngles(obs, satellite.eciToEcf(p.eci, p.gmst)).azimuth / RAD : 0;
}

// The next passes of `sats` over [lat, lon] from `from` for `hours`, highest at least `minEl` degrees:
// [{sat, aos, los, maxEl, maxAt, aosAz, losAz}] in time order.
export function passes(sats, [lat, lon], from, hours = 24, minEl = 10) {
  const obs = { latitude: lat * RAD, longitude: lon * RAD, height: 0.2 };
  const out = [], step = 30000, end = from.getTime() + hours * 3600000;
  const edge = (s, a, b) => { // the crossing of 0° between a (below) and b (above) or the other way, to 1 s
    const up = elevation(s, new Date(b), obs) > 0;
    while (b - a > 1000) {
      const m = (a + b) / 2;
      if ((elevation(s, new Date(m), obs) > 0) === up) b = m; else a = m;
    }
    return b;
  };
  for (const s of sats) {
    let t = from.getTime(), prev = elevation(s, new Date(t), obs), aos = prev > 0 ? t : null, max = prev, maxAt = t;
    for (t += step; t <= end + 3 * 3600000; t += step) {
      const e = elevation(s, new Date(t), obs);
      if (prev <= 0 && e > 0) { if (t > end) break; aos = edge(s, t - step, t); max = e; maxAt = t; }
      if (aos !== null && e > max) { max = e; maxAt = t; }
      if (prev > 0 && e <= 0 && aos !== null) {
        const los = edge(s, t - step, t);
        if (max >= minEl) {
          out.push({ sat: s, aos: new Date(aos), los: new Date(los), maxEl: max, maxAt: new Date(maxAt),
            aosAz: azimuth(s, new Date(aos), obs), losAz: azimuth(s, new Date(los), obs), now: aos <= from.getTime() });
        }
        aos = null;
      }
      prev = e;
    }
  }
  return out.sort((a, b) => a.aos - b.aos);
}

export const compass = (az) => ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][Math.round((((az % 360) + 360) % 360) / 45) % 8];

// A ground track as line pieces, split where it crosses 180°.
function track(s, from, minutes) {
  const pieces = [[]];
  let last = null;
  for (let m = -10; m <= minutes; m += 1) {
    const p = where(s, new Date(from.getTime() + m * 60000));
    if (!p) continue;
    if (last !== null && Math.abs(p.lon - last) > 180) pieces.push([]);
    pieces[pieces.length - 1].push([p.lat, p.lon]);
    last = p.lon;
  }
  return pieces;
}

// The ground a satellite at `alt` km can see, as a radius in metres.
const footprint = (alt) => Math.acos(R_EARTH / (R_EARTH + alt)) * R_EARTH * 1000;

export class SatMap {
  constructor(el, world) {
    this.map = L.map(el, { worldCopyJump: true, minZoom: 1, maxZoom: 9, zoomSnap: 0.5, attributionControl: false })
      .setView([30, -40], 1.5);
    L.geoJSON(world.land, { style: { color: "#3f6b4c", weight: 1, fillColor: "#24402c", fillOpacity: 1 }, interactive: false }).addTo(this.map);
    L.geoJSON(world.borders, { style: { color: "#3f6b4c", weight: 0.6, opacity: 0.8 }, interactive: false }).addTo(this.map);
    this.tracks = L.layerGroup().addTo(this.map);
    this.dots = L.layerGroup().addTo(this.map);
    this.radio = L.layerGroup().addTo(this.map);
    this.sats = [];
    this.sel = null;
    this.home = null;
    this.onPick = null;
    this.coverage = true;
  }

  setHome(latlon, label) {
    if (this.homeMark) this.homeMark.remove();
    this.home = latlon;
    if (!latlon) return;
    this.homeMark = L.circleMarker(latlon, { radius: 7, color: "#5aa9ff", weight: 3, fillColor: "#5aa9ff", fillOpacity: 0.25 })
      .bindTooltip(label, { permanent: true, direction: "right", className: "lbl home" }).addTo(this.map);
  }

  setSats(sats) {
    this.sats = sats;
    if (this.sel && !sats.includes(this.sel)) this.sel = null;
    this.drawTracks();
    this.tick();
  }

  pick(s) {
    this.sel = this.sel === s ? null : s;
    this.drawTracks();
    this.tick();
    this.onPick?.(this.sel);
  }

  drawTracks() {
    this.tracks.clearLayers();
    const now = new Date();
    for (const s of this.sats) {
      const on = s === this.sel;
      for (const piece of track(s, now, on ? 100 : 95)) {
        if (piece.length > 1) {
          L.polyline(piece, { color: on ? "#ffd84a" : "#c9b45a", weight: on ? 2.5 : 1, opacity: on ? 0.95 : 0.45,
            dashArray: on ? null : "4 5", interactive: false }).addTo(this.tracks);
        }
      }
    }
    this.trackedAt = now;
  }

  tick() {
    this.dots.clearLayers();
    const now = new Date();
    if (now - (this.trackedAt || 0) > 60000) this.drawTracks();
    for (const s of this.sats) {
      const p = where(s, now);
      if (!p) continue;
      const on = s === this.sel;
      if (on || this.coverage) { // the area that can hear it: everywhere it is above the horizon
        L.circle([p.lat, p.lon], { radius: footprint(p.alt), color: on ? "#ffd84a" : "#3ddc84", weight: on ? 1.5 : 1,
          opacity: on ? 0.9 : 0.5, fillColor: on ? "#ffd84a" : "#3ddc84", fillOpacity: on ? 0.14 : 0.07,
          interactive: false }).addTo(this.dots);
      }
      const dot = L.circleMarker([p.lat, p.lon], { radius: on ? 8 : 6, color: "#0a0a0a", weight: 2,
        fillColor: on ? "#ffd84a" : "#3ddc84", fillOpacity: 1 })
        .bindTooltip(s.name, { permanent: true, direction: "right", className: on ? "lbl on" : "lbl" })
        .addTo(this.dots);
      dot.on("click", () => this.pick(s));
      const age = (Date.now() / 1000 - (946684800 + satrecEpoch(s))) / 86400;
      dot.bindPopup(() => `<b>${s.name}</b><br>NORAD ${s.norad}<br>${p.lat.toFixed(1)}°, ${p.lon.toFixed(1)}° · ${Math.round(p.alt)} km up<br>TLE ${age.toFixed(1)} days old`);
    }
  }

  start() {
    this.timer ??= setInterval(() => this.tick(), 5000);
  }

  // The radio's own: its GPS position (or null) and its waypoints [{name, lat, lon}].
  setRadio(pos, waypoints, name) {
    this.radio.clearLayers();
    for (const w of waypoints) {
      L.circleMarker([w.lat, w.lon], { radius: 4, color: "#ff9f43", weight: 2, fillColor: "#ff9f43", fillOpacity: 0.6 })
        .bindTooltip(w.name, { direction: "top", className: "lbl wp" }).addTo(this.radio);
    }
    if (pos) {
      L.circleMarker([pos.lat, pos.lon], { radius: 8, color: "#ffffff", weight: 3, fillColor: "#ff6b6b", fillOpacity: 1 })
        .bindTooltip(`${name || "RT-950 Pro"} (${pos.fix})`, { permanent: true, direction: "left", className: "lbl radio" }).addTo(this.radio);
    }
  }

  fit() { setTimeout(() => this.map.invalidateSize(), 50); }
}
