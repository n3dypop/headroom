// Writes tests/parity.json: what the desktop client must show for a set of server views, as the widget's own functions
// (packages/scriptable/Headroom.js) judge and word it. src/model.rs is tested against this file, so the client and the widget
// never drift apart; CI runs this script again and fails if the file changes.
//
//   node scripts/make-parity.mjs          write the file
//   node scripts/make-parity.mjs --check  fail if the file is not what the widget gives now
//
// Clock times depend on the time zone, so the views are judged in a fixed one (the Rust test uses the same).
const TIME_ZONE = "Asia/Tokyo";
process.env.TZ = TIME_ZONE;

import { readFileSync, writeFileSync } from "node:fs";
import vm from "node:vm";

const code = readFileSync(new URL("../../../packages/scriptable/Headroom.js", import.meta.url), "utf8");
const module = { exports: {} };
vm.runInContext(`(async () => {\n${code}\n})()`, vm.createContext({ module, console, Intl, Date, Math, JSON, encodeURIComponent, Number, String, Object, Boolean }));
const lib = module.exports;

// ---- What the notch, its card and the tray show (src/model.rs mirrors these) ----

/** The limit a provider's ring shows: its 5-hour limit, else its weekly one, else its first */
function headlineOf(group) {
  const windows = group.rows.filter((r) => r.kind === "window").map((r) => r.window);
  return windows.find((w) => w.id === "five_hour") ?? windows.find((w) => w.id === "seven_day") ?? windows[0] ?? null;
}

/** The thin outer ring: the weekly limit, when the ring itself shows another one */
function weeklyOf(group, headline) {
  if (!headline || headline.id === "seven_day") return null;
  return group.rows.find((r) => r.kind === "window" && r.window.id === "seven_day")?.window ?? null;
}

/** "45m", "2h 18m", "<1m" */
function countdownText(ms) {
  if (ms < 60_000) return "<1m";
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 60) return `${minutes}m`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, "0")}m`;
}

/** The time line of a limit: the reset (↻) or, when it will run out first, the run-out time (⚠) */
function timeLine(w, now) {
  const t = lib.timeShort(w, now);
  if (!t) return { text: "", warn: false };
  const mark = t.warn ? "⚠" : t.symbol === "start" ? "⧗" : t.symbol === "unknown" ? "?" : "↻";
  const body = t.kind === "timer" ? countdownText(t.date.getTime() - now.getTime()) : t.text;
  return { text: `${mark} ${body}`, warn: Boolean(t.warn) };
}

/** The pieces of a ring or a bar (fractions 0..1): likely left after reset (solid), likely used before it (light), recent (gray) */
function pieces(w, now) {
  const s = lib.barSegmentsAt(w, now);
  return { solid: Math.max(0, s.remaining - s.projected), projected: s.projected, recent: s.recent, faded: Boolean(s.faded), runsOut: Boolean(s.runsOut) };
}

function notchModel(view, now) {
  return lib.groupsOf(view, "", now, { allScoped: true }).map((g) => {
    const headline = headlineOf(g);
    const weekly = weeklyOf(g, headline);
    const fresh = lib.freshnessOf(view, g.provider, now);
    const time = headline ? timeLine(headline, now) : { text: "", warn: false };
    return {
      provider: g.provider,
      name: g.name,
      plan: g.plan,
      color: lib.BRAND_COLORS[g.provider] ?? "#8e8e93",
      headline: headline && { id: headline.id, text: lib.remainingText(headline), pieces: pieces(headline, now), warn: time.warn },
      weekly: weekly && { pieces: pieces(weekly, now) },
      stale: fresh?.level === "stale" || fresh?.level === "old",
      fresh: fresh ? { level: fresh.level, color: lib.FRESH_COLORS[fresh.level] ?? "#8e8e93" } : null,
      message: g.message,
      rows: g.rows.map((r) => {
        if (r.kind !== "window") return { missing: true, label: r.label ?? "5h limit", text: r.text };
        const w = r.window;
        const t = timeLine(w, now);
        return { missing: false, id: w.id, label: lib.rowLabel(w), left: `${lib.remainingText(w)} left`, pace: lib.paceText(w) ?? "", time: t.text, warn: t.warn, pieces: pieces(w, now) };
      }),
    };
  });
}

/** The tray's menu lines and tooltip (the tooltip holds 127 characters) */
function trayModel(cells) {
  const lines = cells.map((c) => {
    if (!c.headline) return `${c.name} — ${c.message ?? "No data"}`;
    const row = c.rows.find((r) => r.id === c.headline.id);
    return `${c.name} — ${c.headline.text} left${row ? ` (${row.label})` : ""}${row?.time ? ` · ${row.time}` : ""}`;
  });
  const parts = cells.filter((c) => c.headline).map((c) => `${c.name} ${c.headline.text}`);
  const tooltip = parts.length > 0 ? `Headroom — ${parts.join(" · ")}` : "Headroom";
  return { lines, tooltip: tooltip.length > 127 ? `${tooltip.slice(0, 126)}…` : tooltip };
}

// ---- What the details window shows (the widget's details screen: detailHtml; src/model.rs mirrors these) ----

/** Text the widget escaped for its HTML, as plain text again */
const plain = (html) => String(html).replace(/&(amp|lt|gt|quot|#39);/g, (_, e) => ({ amp: "&", lt: "<", gt: ">", quot: '"', "#39": "'" })[e]);

/**
 * The order of a provider's limits in the details: the overall ones, then its per-model and per-group ones, then the ones shown in
 * the details only; in each, the shorter window first (5h before weekly), else as the view has them (the widget's detailOrder)
 */
function detailOrder(p) {
  const group = (id) => (p.main_window_ids.includes(id) ? 0 : p.windows[id]?.detail_only ? 2 : 1);
  const length = (id) => (id.includes("five_hour") ? 0 : id.includes("seven_day") ? 1 : 2);
  return p.window_ids
    .map((id, i) => ({ id, i }))
    .sort((a, b) => group(a.id) - group(b.id) || length(a.id) - length(b.id) || a.i - b.i)
    .map((x) => x.id);
}

/** Each provider the details show (the widget's default ones), with what its section holds */
function detailModel(view, now) {
  const groups = lib.groupsOf(view, "", now, { allScoped: true });
  return lib.defaultProviders(view).map((id) => {
    const p = view?.[id] ?? null;
    const fresh = p ? lib.freshnessOf(view, id, now) : { level: "unknown" };
    const age = p ? lib.providerAge(p, now) : null;
    const base = {
      provider: id,
      name: lib.PROVIDER_NAMES[id],
      color: lib.BRAND_COLORS[id] ?? "#8e8e93",
      plan: groups.find((g) => g.provider === id)?.plan ?? null,
      // Which PC fetched the values, and how long ago ("" when unknown)
      collector: p?.collector || null,
      age: age === null ? "" : age < 1 ? "now" : lib.formatDuration(age),
      fresh: { level: fresh.level, color: lib.FRESH_COLORS[fresh.level] ?? "#8e8e93" },
    };
    if (!p) {
      const text = lib.missingText(id);
      return { ...base, message: { text: `${lib.SYMBOLS.unknown} ${text}`, hint: text === lib.NOT_SET_UP ? lib.NOT_SET_UP_HINT : "" }, missing_five_hour: false, limits: [] };
    }
    const message = p.error_code
      ? { text: `${lib.SYMBOLS.runout} ${plain(lib.esc(lib.DETAIL_ERROR_NAMES[p.error_code] ?? lib.ERROR_NAMES[p.error_code]))}`, hint: lib.errorHint(p.error_code, id) }
      : p.window_ids.length === 0 ? { text: `${lib.SYMBOLS.runout} No limits to show`, hint: "" } : null;
    return {
      ...base,
      message,
      missing_five_hour: lib.missingFiveHour(p),
      limits: detailOrder(p).map((wid) => {
        const w = lib.atDisplayTime(p.windows[wid], now, p);
        return {
          id: wid,
          label: lib.limitLabel(w),
          left: `${w.reset_passed ? `${lib.RESET_MARK} ` : ""}${lib.remainingText(w)}`,
          old: w.value_status === "old",
          pieces: pieces(w, now),
          tiles: lib.detailTiles(w, now).map((t) => ({ caption: t.caption, main: plain(t.main), sub: t.sub ?? "", warn: Boolean(t.warn), wide: Boolean(t.wide) })),
        };
      }),
    };
  });
}

// ---- The details' weekly chart and history (the widget's detailChart and the history in detailHtml) ----

/** The chart's size and the inset of its lines, as the details screen draws it (the client draws at its own size) */
const CHART_W = 340;
const CHART_H = 140;
const INSET = 3;

/**
 * What the weekly chart draws for the shown providers (null without a weekly limit), in pixels of a width × height plot: the day lines,
 * the 0, 50 and 100% lines, each provider's resets, even pace, usage lines (lower ones in front: drawn last) and forecast, the weekday
 * labels, and the legend (null: "No weekly data yet")
 */
function chartModel(view, trends, providers, now, width = CHART_W, height = CHART_H) {
  const range = lib.weekRange(now);
  const series = providers.map((provider) => {
    const window = view?.[provider]?.windows?.seven_day ?? null;
    const t = trends?.[provider];
    const points = window && t && t.windowId === window.id ? t.points.filter((p) => p.at >= range.start && p.at < range.end) : null;
    return { provider, window, points };
  }).filter((x) => x.window);
  if (series.length === 0) return null;
  const marks = lib.trendMarks(series, range, now, width, height);
  const has = (x) => Boolean(x.points && x.points.length > 0);
  const color = (p) => lib.BRAND_COLORS[p];
  return {
    days: range.days.slice(1, -1).map((t) => lib.trendX(t, range, width)),
    grid: [0, 50, 100].map((level) => lib.trendY(level, height, INSET)),
    resets: marks.resets.map((r) => ({ x: r.x, color: r.hex })),
    guides: marks.guides.map((g) => ({ from: g.from, to: g.to, color: g.hex })),
    lines: lib.trendDrawOrder(series.filter(has)).map((x) => ({
      provider: x.provider, color: color(x.provider), lines: lib.sparkLines(x.points, now, width, height, INSET, lib.TREND_HOURS, range),
    })),
    forecasts: marks.forecasts.map((m) => ({ from: m.from, to: m.to, color: m.hex, runs_out: Boolean(m.runsOut) })),
    labels: lib.WEEKDAYS.map((text, i) => ({
      x: (lib.trendX(range.days[i], range, width) + lib.trendX(range.days[i + 1], range, width)) / 2, text, today: i === now.getDay(),
    })),
    scale: [{ y: lib.trendY(100, height, INSET) + 10, text: "100%" }, { y: lib.trendY(0, height, INSET) - 3, text: "0%" }],
    legend: series.some(has) ? series.map((x) => ({ provider: x.provider, name: lib.PROVIDER_NAMES[x.provider], color: color(x.provider) })) : null,
  };
}

/** Time of day on the 24-hour clock with a two-digit hour (the widget's timeOfDay) */
const timeOfDay = (date) => new Intl.DateTimeFormat("en-US", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(date);

/** The history: the last 30 events (one provider's and those of none, when one is given), newest first, by day (null: not read) */
function historyModel(events, provider, now) {
  if (events === null) return null;
  const shown = events.filter((e) => !provider || e.provider === provider || e.provider === null).slice(-30).reverse();
  const days = [];
  for (const e of shown) {
    const at = Date.parse(e.created_at ?? "");
    const date = Number.isFinite(at) ? new Date(at) : null;
    const day = date ? lib.dayLabel(date, now) : "";
    if (days.length === 0 || days[days.length - 1].day !== day) days.push({ day, rows: [] });
    days[days.length - 1].rows.push({
      time: date ? timeOfDay(date) : "",
      provider: e.provider,
      limit: lib.historyLimit(e),
      what: lib.eventPhrase(e),
    });
  }
  return days;
}

// ---- The views ----

const NOW = new Date("2026-11-16T13:05:00.000Z");
const at = (minutes, from = NOW) => new Date(from.getTime() + minutes * 60000).toISOString();

/** A sanitized view back in the server's shape (the id lists as comma-separated text) */
function serverShape(view) {
  const out = { view_version: view.view_version, data_version: view.data_version, boundaries: view.boundaries };
  for (const p of ["claude", "codex", "gemini"]) {
    const v = view[p];
    out[p] = v && { ...v, main_window_ids: v.main_window_ids.join(","), window_ids: v.window_ids.join(",") };
  }
  return out;
}

const win = (id, used, o = {}) => ({
  id, label: o.label ?? id, scope: o.scope ?? null, used_percent: used,
  recent_consumed_percent: o.recent ?? null, recent_quality: o.quality ?? (o.recent === undefined ? "unknown" : "exact"),
  recent_minutes: id.includes("five_hour") ? 60 : 1440, confidence: o.confidence ?? "high",
  fetched_at: o.fetched === null ? null : at(-(o.age ?? 1)),
  resets_at: o.resets === null ? null : at(o.resets ?? (id.includes("five_hour") ? 180 : 3 * 1440)),
  eta_at: null, reset_first: null, eta_minutes: null, rate_15m: o.rate15 ?? null,
  rate_60m: o.rate60 ?? o.rate ?? null, rate_24h: o.rate ?? null,
  ...(o.noPace ? {} : { rate_pace: o.pace ?? o.rate ?? 0 }),
  detail_only: o.detail === true,
});
const provider = (windows, o = {}) => ({
  status: o.status ?? "ok", plan: o.plan ?? "pro", error_code: o.error ?? null, blocked: o.blocked ?? false, collector: "desktop",
  main_window_ids: windows.filter((w) => !w.scope).map((w) => w.id).join(","),
  window_ids: windows.map((w) => w.id).join(","),
  windows: Object.fromEntries(windows.map((w) => [w.id, w])),
});
const body = (providers) => ({ view_version: 1, data_version: 7, boundaries: null, claude: null, codex: null, ...providers });

const OFFSETS = [0, 2, 30, 4 * 60, 2 * 1440];
const cases = [];
for (const { name } of lib.DEMO_SCENARIOS) cases.push({ name: `demo ${name}`, body: serverShape(lib.demoResult(name, NOW).view), offsets: OFFSETS });

// A used-up weekly limit holds the 5-hour one (shown used up, resetting with the weekly one) until the weekly one resets
cases.push({
  name: "a used-up weekly limit holds the 5h one",
  body: body({
    claude: provider([win("five_hour", 30, { recent: 2, rate: 3 }), win("seven_day", 100, { resets: 2 * 1440 })], { blocked: true }),
    codex: provider([win("five_hour", 0, { resets: null }), win("seven_day", 100, { resets: 600 })], { blocked: true }),
    gemini: provider([win("five_hour", 0, { resets: null }), win("seven_day", 100, { resets: 3 * 1440 }),
      win("seven_day_argon", 100, { scope: "Argon", resets: 1440 })], { blocked: true }),
  }),
  offsets: [0, 30, 700],
});

// A 5-hour limit used up on its own until after the weekly one resets keeps its own reset (one resetting first is held)
cases.push({
  name: "a 5h limit used up past the weekly reset keeps its own",
  body: body({
    claude: provider([win("five_hour", 100, { resets: 240 }), win("seven_day", 100, { resets: 90 })], { blocked: true }),
    codex: provider([win("five_hour", 100, { resets: 60 }), win("seven_day", 100, { resets: 180 })], { blocked: true }),
    gemini: provider([win("five_hour", 100, { resets: null }), win("seven_day", 100, { resets: 120 })], { blocked: true }),
  }),
  offsets: [0, 100, 200],
});
cases.push({
  name: "a 5h limit used up while the weekly reset is unknown is held",
  body: body({
    claude: provider([win("five_hour", 100, { resets: 60 }), win("seven_day", 100, { resets: null })], { blocked: true }),
    codex: provider([win("five_hour", 40, { resets: 60 }), win("seven_day", 100, { resets: null })], { blocked: true }),
    gemini: null,
  }),
  offsets: [0, 90],
});

cases.push({
  name: "small remainders, odd names and scopes",
  body: body({
    claude: provider([
      win("five_hour", 99.7, { recent: 0.5, rate: 0.2 }),
      win("seven_day", 99.9996, { rate: 0.01, quality: "approx", recent: 0.1 }),
      win("window_120m", 40, { scope: "Opus" }),
      win("window_90m", 12, { scope: "two words!" }),
      win("window_2880m", 5, { scope: "Codex extra" }),
      win("burst", 3, { label: "Burst", scope: "Fable" }),
      win("odd", 3, { label: "not one word", scope: "Argon" }),
      win("monthly_x", 50, { scope: "codex_other", confidence: "low" }),
    ], { plan: "max" }),
    codex: provider([win("primary", 10, { label: "Primary" }), win("secondary", 20)], { plan: "plus" }),
  }),
  offsets: [0, 60],
});
cases.push({
  name: "runs out, then the run-out time passes",
  body: body({
    claude: provider([win("five_hour", 90, { recent: 20, rate: 30 }), win("seven_day", 40, { rate: 2.5, rate60: 12.34 })]),
    codex: provider([win("five_hour", 50, { rate: 600, resets: 3000 }), win("seven_day", 10, { rate: 0.05, noPace: true })]),
  }),
  offsets: [0, 19.5, 20.5, 25, 179, 181],
});
cases.push({
  name: "age, unknown times and limits",
  body: body({
    claude: provider([win("five_hour", 30, { age: 50, resets: null }), win("seven_day", 0, { age: 50, resets: null, rate: 0 })]),
    codex: provider([win("five_hour", 100, { resets: 40, recent: 10 }), win("seven_day", 70, { recent: 3, rate: 0.5, confidence: "insufficient" })], { blocked: true }),
    gemini: provider([win("five_hour", 5, { fetched: null, rate: 1 }), win("seven_day", 6, { fetched: null })], { status: "stale" }),
  }),
  offsets: [0, 30, 45, 61, 120],
});
cases.push({
  name: "stopped and failed providers",
  body: body({
    claude: { ...provider([win("five_hour", 30)], { error: "access_denied", status: "error" }), blocked: true },
    codex: { status: "error", plan: "nope", error_code: "fetch_failed", main_window_ids: "", window_ids: "", windows: {} },
    gemini: { status: "unavailable", plan: null, error_code: "weird", main_window_ids: "", window_ids: "", windows: {} },
  }),
  offsets: [0],
});
cases.push({
  name: "weekly only, scoped at the limit, other makers",
  body: body({
    claude: provider([win("seven_day", 20), win("seven_day_fable", 100, { scope: "Fable", resets: 600 }), win("five_hour_x", 100, { scope: "Claude and GPT", detail: true })]),
    codex: provider([win("seven_day", 41), win("codex_other_seven_day", 12, { scope: "codex_other" })], { status: "error" }),
  }),
  offsets: [0, 601],
});
cases.push({
  name: "rates over 15 minutes, recent amounts and PCs",
  body: body({
    claude: { ...provider([
      win("five_hour", 35, { rate: 4, rate60: 6.25, rate15: 30, recent: 7.25, quality: "approx", confidence: "medium" }),
      win("seven_day", 62, { rate: 0.8, rate15: 9, confidence: "low" }),
    ]), collector: "macbook-pro" },
    codex: { ...provider([win("five_hour", 20, { rate15: 1, rate: null, noPace: true, age: 200 }), win("seven_day", 30, { rate: 0, confidence: "insufficient" })]), collector: "a-name-longer-than-thirty-two-chars" },
  }),
  offsets: [0, 45, 3000],
});
cases.push({
  name: "a long label and extra fields",
  body: { ...body({ claude: provider([win("five_hour", 12.5, { label: "x".repeat(40) })]) }), extra: { a: 1 }, codex: null },
  offsets: [0],
});
{
  const b = body({ claude: provider([win("five_hour", 1)]) });
  delete b.gemini;
  cases.push({ name: "no gemini key", body: b, offsets: [0] });
}

cases.push({
  name: "rounding edges and numbers written in exponent form",
  body: body({
    claude: provider([
      win("five_hour", 0.49999999999999994, { rate: 1e21 }),
      win("seven_day", 99.5, { rate: 1.5e-7, recent: 0.5 }),
      win("window_60m", 12.5, { scope: "Fable", rate: 9.95 }),
    ]),
    codex: provider([win("five_hour", 2.5, { rate: 9.949999 }), win("seven_day", 50.5, { rate: 10.5 })]),
  }),
  offsets: [0],
});
{
  // An empty scope (falsy to the widget), a long label of an unknown limit, the id lists in another order than the windows
  const b = body({
    claude: provider([
      win("five_hour", 10),
      win("seven_day_blank", 20, { scope: "" }),
      win("burst_x", 30, { label: "Abcdefghijklmnopqrstuvwxyz0123", scope: "Fable" }),
      win("burst_y", 40, { label: "x".repeat(30), scope: "Opus" }),
    ]),
  });
  b.claude.window_ids = "burst_y,seven_day_blank,five_hour,burst_x";
  b.claude.main_window_ids = "five_hour";
  cases.push({ name: "empty scope, long labels, ids in another order", body: b, offsets: [0] });
}
{
  // Times in the other forms the date format allows: a date alone (UTC), no offset (local time), an offset, a long fraction,
  // and forms that aren't it. (Date.parse also reads other forms, like "Mon, 16 Nov 2026 14:05:00", with rules of its own; the server
  // writes the ISO form only, and the client reads no other)
  const w = (id, resets, fetched = at(-1)) => ({ ...win(id, 30, { rate: 3 }), resets_at: resets, fetched_at: fetched });
  cases.push({
    name: "times in other forms",
    body: body({
      claude: provider([
        w("five_hour", "2026-11-16T23:05:00+09:00", "2026-11-16T22:04:00.123456+09:00"),
        w("seven_day", "2026-11-19"),
        w("window_60m", "2026-11-16T23:35", "2026-11-16T22:00"),
        w("window_90m", "2026-11-16T23:05+09"),
        w("window_120m", "2026-02-30T10:00:00Z"),
        w("window_180m", "2026-11-16T25:00:00Z"),
        w("window_240m", "2026-11"),
        w("window_300m", "2026"),
      ].map((x) => ({ ...x, scope: x.id === "five_hour" || x.id === "seven_day" ? null : "Fable" }))),
    }),
    offsets: [0, 30, 1440],
  });
}
// Views given as JSON text, so the numbers reach both parsers as written
const texts = [
  { name: "a data version written past the last safe digit", text: '{"view_version":1,"data_version":9007199254740991.36,"claude":null,"codex":null}' },
  { name: "a used percent written with more digits than a double holds", text: `{"view_version":1,"data_version":1,"claude":${JSON.stringify(provider([win("five_hour", 1)])).replace('"used_percent":1,', '"used_percent":0.499999999999999972244,')},"codex":null}` },
];

// Bodies the widget refuses (the client keeps what it showed before)
const good = () => body({ claude: provider([win("five_hour", 10), win("seven_day_fable", 5, { scope: "Fable" })]) });
const bad = [];
const badCase = (name, edit) => {
  const b = good();
  edit(b);
  bad.push({ name, body: b });
};
badCase("unknown view version", (b) => (b.view_version = 2));
badCase("no codex key", (b) => delete b.codex);
badCase("negative data version", (b) => (b.data_version = -1));
badCase("fractional data version", (b) => (b.data_version = 1.5));
badCase("data version as text", (b) => (b.data_version = "7"));
badCase("window under another id", (b) => (b.claude.windows.five_hour.id = "seven_day"));
badCase("window list misses one", (b) => (b.claude.window_ids = "five_hour"));
badCase("window list repeats one", (b) => (b.claude.window_ids = "five_hour,five_hour,seven_day_fable"));
badCase("main list holds a scoped one", (b) => (b.claude.main_window_ids = "five_hour,seven_day_fable"));
badCase("used percent as text", (b) => (b.claude.windows.five_hour.used_percent = "10"));
badCase("bad window id", (b) => {
  b.claude.windows["Five"] = { ...b.claude.windows.five_hour, id: "Five" };
  delete b.claude.windows.five_hour;
  b.claude.window_ids = "Five,seven_day_fable";
  b.claude.main_window_ids = "Five";
});
badCase("provider is a list", (b) => (b.codex = []));
badCase("windows is a list", (b) => (b.claude.windows = []));
badCase("no windows", (b) => delete b.claude.windows);
bad.push({ name: "not an object", body: [1, 2] });
bad.push({ name: "too many limits for the client", body: body({ claude: provider(Array.from({ length: 257 }, (_, i) => win(`window_${i + 1}m`, 1, { scope: "Fable" }))) }), clientOnly: true });
const badTexts = [
  { name: "a data version past the largest safe one", text: '{"view_version":1,"data_version":9007199254740993,"claude":null,"codex":null}' },
  // The client refuses these on purpose (the widget takes them): a number too large for a double, a lone surrogate. Neither is
  // in what the server writes; the client keeps what it showed and says the answer isn't a view
  { name: "a number too large for a double", text: '{"view_version":1,"data_version":1,"claude":null,"codex":null,"x":1e400}', clientOnly: true },
  { name: "a lone surrogate", text: '{"view_version":1,"data_version":1,"claude":null,"codex":null,"x":"\\ud800"}', clientOnly: true },
];

// Times as Date.parse reads them, in a zone with daylight saving time too (offsetless times are local), and the forms the client
// doesn't read (it reads only what the server writes: see parse_time in src/model.rs)
const DATE_TEXTS = [
  "2026-11-16T13:05:00.000Z", "2026-11-16T13:05:00.123456Z", "2026-11-16T22:05:00+09:00", "2026-11-16T08:05-05:00",
  "2026-11-16", "2026-11", "2026", "2026-02-30", "2026-02-31T10:00:00Z", "2026-11-16T22:05", "2026-11-16T22:05:30.5",
  // New York: 2026-03-08 02:30 doesn't exist (moves forward), 2026-11-01 01:30 happens twice (the first)
  "2026-03-08T02:30", "2026-03-08T01:59:59", "2026-03-08T03:00", "2026-11-01T01:30", "2026-11-01T00:59", "2026-11-01T02:00",
  "2026-11-16T23:05+09", "2026-11-16T25:00:00Z", "2026-13-01", "2026-11-32", "2026-11-16T12:60Z", "2026-11-16T13:05:00.Z",
  "", "x", "2026-11-16t13:05:00z",
];
const NOT_READ = ["2026-11-16T24:00:00.000Z", "+002026-11-17T00:00:00.000Z", "Mon, 16 Nov 2026 14:05:00"];
function datesIn(zone) {
  process.env.TZ = zone;
  const times = DATE_TEXTS.map((text) => {
    const ms = Date.parse(text);
    return { text, ms: Number.isFinite(ms) ? ms : null };
  });
  for (const text of NOT_READ) times.push({ text, ms: null });
  process.env.TZ = TIME_ZONE;
  return { zone, times };
}
bad.push({ name: "null", body: null });

// ---- Weekly series and events, as the server sends them ----

/** The demo's weekly series (the widget's demoResult draws the same sawtooth), in the server's shape */
function demoSeries(view, p, now, name) {
  const w = view?.[p]?.windows?.seven_day;
  if (!w || name === "nochart" || name === "error" || name === "offline") return null;
  const iso = (m) => new Date(now.getTime() + m * 60000).toISOString();
  const resetAgo = 7 * 1440 - (Date.parse(w.resets_at) - now.getTime()) / 60000;
  const list = [];
  for (let m = -lib.TREND_HOURS * 60; m <= 0; m += 120) {
    const sinceReset = m + resetAgo;
    const used = sinceReset >= 0
      ? Math.max(0, w.used_percent * (sinceReset / Math.max(1, resetAgo)))
      : Math.min(95, 70 * ((sinceReset + 7 * 1440) / (7 * 1440)));
    list.push({ at: iso(m), used_percent: Math.round(used * 10) / 10, break: sinceReset >= 0 && sinceReset < 120 ? "reset" : null });
  }
  return { provider: p, boundary: "#0", windows: { seven_day: list } };
}

/** The series each shown provider's chart takes (sanitized as the widget does, for the provider's weekly limit) */
function trendsOf(series, now) {
  const out = {};
  for (const [p, b] of Object.entries(series)) {
    const points = b && lib.sanitizeHistory(JSON.parse(JSON.stringify(b)), p, "seven_day", now, lib.TREND_HOURS);
    if (points) out[p] = { windowId: "seven_day", points };
  }
  return out;
}

const charts = [];
for (const { name } of lib.DEMO_SCENARIOS) {
  for (const m of [0, 2 * 1440 + 7 * 60]) {
    const now = new Date(NOW.getTime() + m * 60000);
    const demo = lib.demoResult(name, now);
    const series = Object.fromEntries(lib.PROVIDER_ORDER.map((p) => [p, demoSeries(demo.view, p, now, name)]).filter(([, b]) => b));
    // The sawtooth here is the widget's own
    const mine = trendsOf(series, now);
    if (JSON.stringify(mine) !== JSON.stringify(demo.trends)) throw new Error(`the demo series of "${name}" differs from the widget's`);
    charts.push({ name: `demo ${name}`, now: now.toISOString(), body: serverShape(demo.view), series,
      chart: chartModel(demo.view, mine, lib.defaultProviders(demo.view), now) });
  }
}
{
  // Points out of the week, a gap (joined), a reset (not joined), one point alone, more than 240 points (thinned)
  const view = lib.sanitizeView(body({
    claude: provider([win("five_hour", 30), win("seven_day", 40, { rate: 0.5, pace: 0.5 })]),
    codex: provider([win("seven_day", 90, { rate: 2, pace: 2, resets: 2 * 1440 })]),
  }));
  const claude = [];
  for (let m = -9 * 1440; m <= 0; m += 15) {
    if (m > -3 * 1440 && m < -2 * 1440) continue;
    claude.push({ at: at(m), used_percent: Math.max(0, Math.min(100, 40 + m / 200)), break: m === -2 * 1440 ? "gap" : m === -1440 ? "reset" : null });
  }
  const codexOne = [{ at: at(-30), used_percent: 88.25, break: null }];
  for (const m of [0, 3 * 1440 + 11 * 60]) {
    const now = new Date(NOW.getTime() + m * 60000);
    const series = {
      claude: { provider: "claude", boundary: "#0", windows: { seven_day: claude } },
      codex: { provider: "codex", boundary: "#0", windows: { seven_day: codexOne } },
    };
    charts.push({ name: "gaps, a reset, a lone point and thinning", now: now.toISOString(), body: serverShape(view), series,
      chart: chartModel(view, trendsOf(series, now), lib.defaultProviders(view), now) });
  }
  charts.push({ name: "no weekly data yet", now: NOW.toISOString(), body: serverShape(view), series: {},
    chart: chartModel(view, {}, lib.defaultProviders(view), NOW) });
}

// Series the widget takes or refuses (null) for a provider's weekly limit
const histories = [];
{
  const ok = (list, o = {}) => ({ provider: "claude", boundary: "#0", windows: { seven_day: list }, ...o });
  const p = (m, used, brk = null) => ({ at: at(m), used_percent: used, break: brk });
  const add = (name, b) => histories.push({ name, body: b, points: lib.sanitizeHistory(JSON.parse(JSON.stringify(b)), "claude", "seven_day", NOW, lib.TREND_HOURS) });
  add("sorted, out of range and in the future", ok([p(-60, 20), p(-120, 10), p(-171 * 60, 5), p(0.5, 21), p(2, 22)]));
  add("another limit only", { provider: "claude", boundary: "#0", windows: { five_hour: [p(-1, 1)] } });
  add("another provider", ok([p(-1, 1)], { provider: "codex" }));
  add("a used percent over 100", ok([p(-1, 100.5)]));
  add("a bad break", ok([p(-1, 1, "jump")]));
  add("no break key", ok([{ at: at(-1), used_percent: 1 }]));
  add("a bad time", ok([{ at: "soon", used_percent: 1, break: null }]));
  add("not a list", ok("x"));
  add("no windows", { provider: "claude" });
  add("thinned with a break dropped", ok(Array.from({ length: 600 }, (_, i) => p(-600 * 15 + i * 15, i / 6, i === 301 ? "reset" : null))));
}

// Events, and the history the details show from them
const events = [];
{
  const e = (seq, kind, minutes, o = {}) => ({ seq, created_at: at(-minutes), kind, provider: "claude", window_id: "five_hour", label: "five_hour",
    scope: null, cycle: "c1", threshold: null, used_percent: null, eta_minutes: null, resets_at: null, blocked: null, error_code: null,
    confirmed: null, last_received_at: null, boundary: "#0", ...o });
  const list = [
    e(1, "threshold", 9 * 1440, { threshold: 80, window_id: "seven_day", label: "seven_day" }),
    e(2, "collection_stopped", 3 * 1440 + 30, { provider: null, window_id: null }),
    e(3, "collection_resumed", 3 * 1440, { provider: null, window_id: null }),
    e(4, "provider_error", 2 * 1440, { provider: "codex", window_id: null, error_code: "login_required" }),
    e(5, "soon", 1440 + 120, { threshold: 30 }),
    e(6, "limit", 1440 + 90),
    e(7, "reset", 1440, { confirmed: true }),
    e(8, "reset", 600, { provider: "codex", confirmed: false }),
    e(9, "anomalous", 300, { provider: "gemini", window_id: "seven_day_argon", scope: "Argon", label: "seven_day_argon" }),
    e(10, "limit", 60, { provider: "gemini", window_id: null }),
    e(11, "threshold", 5, { threshold: 95, provider: "codex", window_id: "window_120m", label: "window_120m" }),
    e(14, "limit", 3, { provider: "gemini", window_id: "partner_seven_day", scope: "Claude and GPT", label: "partner_seven_day" }),
    { seq: 12, kind: "boom", created_at: at(-1) },
    { seq: 0, kind: "limit", created_at: at(-1) },
    e(13, "soon", 2, { threshold: null, created_at: "later" }),
  ];
  const many = Array.from({ length: 40 }, (_, i) => e(100 + i, "threshold", 40 - i, { threshold: 50 + (i % 5) * 10 }));
  const add = (name, b, provider = null) => {
    const sane = lib.sanitizeEvents(JSON.parse(JSON.stringify(b)));
    events.push({ name, body: b, provider, events: sane, history: historyModel(sane ? sane.events : null, provider, NOW) });
  };
  add("every kind, by day", { last_seq: 14, oldest_seq: 1, events: list });
  add("one provider's", { last_seq: 14, oldest_seq: 1, events: list }, "codex");
  add("more than 30", { last_seq: 139, oldest_seq: 100, events: [...many].reverse() });
  add("none", { last_seq: 0, oldest_seq: null, events: [] });
  add("a bad last seq", { last_seq: -1, events: [] });
  add("not a list", { last_seq: 1, events: {} });
}

// ---- Notifications: the time reminders and the alerts the widget tells from events ----

/** The time reminders a view plans (the widget's reminderPlan): kind, provider, limit, cycle, when, the account, title and body */
const plans = [];
for (const { name } of lib.DEMO_SCENARIOS) {
  for (const m of [0, 50, 3 * 60]) {
    const now = new Date(NOW.getTime() + m * 60000);
    const view = lib.demoResult(name, NOW).view;
    plans.push({ name: `demo ${name}`, now: now.toISOString(), body: serverShape(view), reminders: lib.reminderPlan(view, now) });
  }
}

/** The alerts the widget tells from events, with what it is told it already did (opts: lists for its sets) */
const alertCases = [];
{
  const stamps = { claude: "#0", codex: "#0", gemini: null };
  const view = (claude5h) => lib.sanitizeView({ ...body({
    claude: provider([win("five_hour", claude5h.used, { resets: claude5h.resets }), win("seven_day", 40, { rate: 0.4 })], { blocked: claude5h.used >= 100 }),
    codex: provider([win("five_hour", 90, { rate: 30, pace: 30 }), win("seven_day", 85, { rate: 1, resets: 3 * 1440 })]),
  }), boundaries: stamps });
  const full = view({ used: 100, resets: 95 });
  const back = view({ used: 10, resets: 300 });
  const reset = at(-5);
  const ev = (seq, kind, minutes, o = {}) => ({ seq, created_at: at(-minutes), kind, provider: "claude", window_id: "five_hour", label: "five_hour",
    scope: null, cycle: at(95), threshold: null, used_percent: null, eta_minutes: null, resets_at: at(95), blocked: null, error_code: null,
    confirmed: null, last_received_at: null, boundary: "#0", ...o });
  const limit = ev(1, "limit", 30);
  const weekly80 = ev(2, "threshold", 25, { provider: "codex", window_id: "seven_day", label: "seven_day", threshold: 80, cycle: at(3 * 1440), resets_at: at(3 * 1440) });
  const signIn = ev(3, "provider_error", 20, { provider: "gemini", window_id: null, label: null, error_code: "login_required", cycle: null, resets_at: null, boundary: null });
  const stopped = ev(4, "collection_stopped", 15, { provider: null, window_id: null, label: null, cycle: null, resets_at: null, last_received_at: at(-50), boundary: null });
  const resumed = ev(5, "collection_resumed", 10, { provider: null, window_id: null, label: null, cycle: null, resets_at: null, boundary: null });
  const sudden = ev(6, "anomalous", 9, { provider: "codex" });
  const soon5 = ev(7, "soon", 8, { threshold: 5, eta_minutes: 5 });
  const soon30 = ev(8, "soon", 7, { provider: "codex", threshold: 30, eta_minutes: 30, cycle: at(180), resets_at: at(180) });
  const at95 = ev(9, "threshold", 6, { provider: "codex", threshold: 95, cycle: at(180), resets_at: at(180) });
  const old = ev(10, "limit", 13 * 60, { provider: "codex", cycle: at(-600), resets_at: at(60) });
  const lim = ev(11, "limit", 60, { cycle: reset, resets_at: reset });
  const resetEv = ev(12, "reset", 4, { cycle: reset, resets_at: reset, confirmed: true });
  const mark = (e) => lib.eventMark(e);
  const backReminder = { id: `headroom.0000000000000000.back.claude.all.${Math.round(Date.parse(reset) / 60000)}.${lib.accountMark("#0")}.0123abcd`,
    kind: "back", provider: "claude", window_id: "five_hour", cycle: Date.parse(reset), fire_at: Date.parse(reset), boundary: "#0", confirmed: true };
  const add = (name, v, list, opts = {}) => {
    const raw = { last_seq: 20, oldest_seq: 1, events: list };
    const events = lib.sanitizeEvents(JSON.parse(JSON.stringify(raw))).events;
    const sets = {
      ...opts,
      pending: opts.pending === undefined ? [] : opts.pending,
      delivered: opts.delivered ?? [], deliveredIds: opts.deliveredIds ?? [],
    };
    const result = lib.selectAlerts(events, v, NOW, {
      ...sets,
      pending: sets.pending === null ? null : new Set(sets.pending),
      delivered: new Set(sets.delivered), deliveredIds: new Set(sets.deliveredIds), deliveredStamps: null,
    });
    alertCases.push({
      name, now: NOW.toISOString(), body: serverShape(v), events: raw, opts: sets, result,
      notifications: lib.alertNotifications(result.alerts).map((n) => ({ provider: n.provider, title: n.title, body: n.body, seqs: n.alerts.map((a) => a.seq) })),
    });
  };
  add("a limit, 80% of a weekly one, sign-in, a stop; not told: sudden use, 5 minutes left", full, [limit, weekly80, signIn, stopped, sudden, soon5]);
  add("warnings told when time reminders are off", full, [limit, soon30, at95], { times: false });
  add("warnings left to the time reminders", full, [soon30, at95], { times: true });
  add("a stop and its resumption in one batch cancel out", full, [stopped, resumed]);
  add("too old to tell", full, [old]);
  add("a reset after a limit told", back, [resetEv], { told: { limits: [mark(lim)], warned: [] } });
  add("a reset its reminder told", back, [resetEv], { told: { limits: [mark(lim)], warned: [] }, reminders: [backReminder], deliveredIds: [backReminder.id] });
  add("a reset whose reminder still waits", back, [resetEv], { told: { limits: [mark(lim)], warned: [] }, reminders: [{ ...backReminder, confirmed: true }], pending: [backReminder.id] });
  add("a reset while the limit is still full", full, [resetEv], { told: { limits: [mark(lim)], warned: [] } });
  add("a warning told before is not told again", full, [soon30], { times: false, told: { limits: [], warned: [mark(soon30)] } });
}

/** The week's days at times around a change of clocks (a day of 23 or 25 hours) */
function weeksIn(zone) {
  process.env.TZ = zone;
  const weeks = ["2026-03-08T12:00:00Z", "2026-11-01T12:00:00Z", "2026-11-14T23:59:59Z", "2026-11-15T05:00:00Z"]
    .map((t) => ({ now: t, days: lib.weekRange(new Date(t)).days }));
  process.env.TZ = TIME_ZONE;
  return { zone, weeks };
}

const out = {
  note: "Generated by scripts/make-parity.mjs from packages/scriptable/Headroom.js. Do not edit.",
  time_zone: TIME_ZONE,
  // Each view once, with what it shows at several times
  views: cases.map(({ name, body: raw, offsets }) => {
    const view = lib.sanitizeView(JSON.parse(JSON.stringify(raw)));
    if (!view) throw new Error(`the widget refuses the view of "${name}"`);
    return {
      name,
      body: raw,
      shown: offsets.map((m) => {
        const now = new Date(NOW.getTime() + m * 60000);
        const cells = notchModel(view, now);
        return { now: now.toISOString(), cells, tray: trayModel(cells), details: detailModel(view, now) };
      }),
    };
  }).concat(texts.map(({ name, text }) => {
    const view = lib.sanitizeView(JSON.parse(text));
    if (!view) throw new Error(`the widget refuses the view of "${name}"`);
    const cells = notchModel(view, NOW);
    return { name, text, shown: [{ now: NOW.toISOString(), cells, tray: trayModel(cells), details: detailModel(view, NOW) }] };
  })),
  dates: [datesIn("America/New_York"), datesIn(TIME_ZONE)],
  // The details' weekly chart (at the size below), the series and events as taken, and the weeks' days
  chart_size: { width: CHART_W, height: CHART_H },
  charts,
  histories,
  events,
  weeks: [weeksIn("America/New_York"), weeksIn(TIME_ZONE)],
  // Notifications: the time reminders planned, the alerts told from events (and their notifications), and the account marks
  reminders: plans,
  alerts: alertCases,
  account_marks: ["", "#0", "2026-11-16T13:05:00.000Z#12", null].map((b) => ({ boundary: b, mark: lib.accountMark(b) })),
  // The samples the widget offers (name and title, in its order), and what it says over values it saved before (the cached note)
  demo_scenarios: lib.DEMO_SCENARIOS.map(({ name, title }) => ({ name, title })),
  cached_notes: [at(-25), at(-0.4), at(-90), at(-3 * 1440 - 7), "", "later"].map((saved) => ({ saved_at: saved, now: NOW.toISOString(), note: lib.cachedNote(saved, NOW) })),
  // The widget accepts the client-only ones (no bound on the number of limits; numbers and strings JSON.parse takes)
  refused: bad.map(({ name, body: raw, clientOnly }) => {
    if (!clientOnly && lib.sanitizeView(JSON.parse(JSON.stringify(raw))) !== null) throw new Error(`the widget accepts "${name}"`);
    return { name, body: raw };
  }).concat(badTexts.map(({ name, text, clientOnly }) => {
    if (!clientOnly && lib.sanitizeView(JSON.parse(text)) !== null) throw new Error(`the widget accepts "${name}"`);
    return { name, text };
  })),
};

const file = new URL("../tests/parity.json", import.meta.url);
const text = `${JSON.stringify(out, null, 1)}\n`;
if (process.argv.includes("--check")) {
  let before = "";
  try {
    before = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  } catch (_) {}
  if (before !== text) {
    console.error("tests/parity.json is not what the widget gives now: run node scripts/make-parity.mjs, then fix src/model.rs until cargo test passes");
    process.exit(1);
  }
  console.log(`tests/parity.json is current (${out.views.length} views, ${out.refused.length} refused bodies)`);
} else {
  writeFileSync(file, text);
  console.log(`wrote tests/parity.json (${out.views.length} views, ${out.refused.length} refused bodies)`);
}
