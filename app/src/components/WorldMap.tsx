// A plain map of the world for anything with a place (I3's map and A3's map chart): land drawn from Natural Earth's
// 1:110m outlines, which Sepia serves itself from /outlines, so nothing is fetched from anywhere else. It fits itself to
// the places it's given, and draws them through `children`, which gets the projection. A place is a latitude and a
// longitude, as the language writes one. Drawn from the system's tokens only.

import { useEffect, useMemo, useState, type ReactNode } from "react";

/** Latitude, then longitude, in degrees. */
export type LatLon = [number, number];
/** Where a place lands on the drawing. */
export type Project = (at: LatLon) => [number, number];

const W = 432;
const H = 300;
/** The least a map shows, in degrees of latitude, so one place isn't drawn as if from a metre away. */
const LEAST_SPAN = 6;

type Ring = [number, number][];
let outlines: Promise<Ring[]> | undefined;

/** The land's outlines, read once and kept. Each ring is longitude and latitude pairs, as GeoJSON has them. */
function land(): Promise<Ring[]> {
  outlines ??= fetch("/outlines/ne_110m_land.geojson")
    .then((r) => (r.ok ? r.json() : { features: [] }))
    .then((geo: { features?: { geometry?: { type: string; coordinates: unknown } }[] }) => {
      const rings: Ring[] = [];
      for (const f of geo.features ?? []) {
        const g = f.geometry;
        if (g?.type === "Polygon") rings.push(...(g.coordinates as Ring[]));
        else if (g?.type === "MultiPolygon") for (const p of g.coordinates as Ring[][]) rings.push(...p);
      }
      return rings;
    })
    .catch(() => []);
  return outlines;
}

/** A place as the language writes it, `"35.21,24.07"`, or nothing. */
export function parsePlace(value: unknown): LatLon | undefined {
  if (typeof value !== "string") return undefined;
  const [a, b] = value.split(",").map((p) => Number(p.trim()));
  if (!Number.isFinite(a) || !Number.isFinite(b) || Math.abs(a) > 90 || Math.abs(b) > 180) return undefined;
  return [a, b];
}

/** The projection that fits these places with room around them: longitude scaled by the middle latitude, so shapes
 * near the poles aren't stretched sideways more than they need to be. */
export function fitted(places: LatLon[]): Project {
  const lats = places.map((p) => p[0]);
  const lons = places.map((p) => p[1]);
  let [south, north] = places.length ? [Math.min(...lats), Math.max(...lats)] : [-60, 75];
  let [west, east] = places.length ? [Math.min(...lons), Math.max(...lons)] : [-170, 180];
  const mid = (south + north) / 2;
  const k = Math.max(0.2, Math.cos((mid * Math.PI) / 180));
  // Room around them, at least the least span, and the drawing's own shape.
  let latSpan = Math.max(LEAST_SPAN, (north - south) * 1.3);
  let lonSpan = Math.max(LEAST_SPAN / k, (east - west) * 1.3);
  if (lonSpan * k / latSpan < W / H) lonSpan = (latSpan * W) / H / k;
  else latSpan = (lonSpan * k * H) / W;
  const [cLat, cLon] = [(south + north) / 2, (west + east) / 2];
  south = cLat - latSpan / 2;
  north = cLat + latSpan / 2;
  west = cLon - lonSpan / 2;
  east = cLon + lonSpan / 2;
  return ([lat, lon]) => [((lon - west) / (east - west)) * W, ((north - lat) / (north - south)) * H];
}

export function WorldMap({ places, label, children }: { places: LatLon[]; label: string; children: (project: Project) => ReactNode }) {
  const [rings, setRings] = useState<Ring[]>([]);
  useEffect(() => {
    let current = true;
    void land().then((r) => current && setRings(r));
    return () => {
      current = false;
    };
  }, []);
  const key = JSON.stringify(places);
  // Only when the places change.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const project = useMemo(() => fitted(places), [key]);
  const paths = useMemo(
    () =>
      rings
        .map((ring) => {
          const pts = ring.map(([lon, lat]) => project([lat, lon]));
          // A ring wholly off the drawing isn't drawn.
          if (pts.every(([x]) => x < -W) || pts.every(([x]) => x > 2 * W) || pts.every(([, y]) => y < -H) || pts.every(([, y]) => y > 2 * H)) return "";
          return `M${pts.map(([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`).join("L")}Z`;
        })
        .filter(Boolean),
    [rings, project],
  );
  return (
    <svg className="map" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="xMidYMid meet" role="group" aria-label={label}>
      <rect className="sea" width={W} height={H} />
      {paths.map((d, i) => (
        <path key={i} className="land" d={d} />
      ))}
      {children(project)}
    </svg>
  );
}
