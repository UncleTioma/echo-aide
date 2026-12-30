use crate::shell::canvas::PainterCanvas;
use crate::shell::fetch;
use echo_brain::http::CancelToken;
use echo_core::i18n::tr;
use echo_core::textbox::TextBox;
use echo_core::widgets::map::{
    format_coords, google_maps_url, nominatim_url, pan_center, parse_nominatim, pin_screen_pos, plan_cache_eviction,
    visible_tiles, CachedFileMeta, MapLocation, MapState, TileKey, TileLayer, ATTRIBUTION, DEFAULT_CACHE_CAP_BYTES,
};
use echo_platform::uiloop::{self, Event as LoopEvent};
use echo_platform::warn;
use echo_ui::{
    Color, Cursor, Event, ImageId, Input, Point, Rect, Role, Session, Spec, TextAlign, TextOpts, TextStyle, Theme,
    ThemeKind, Ui,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_TILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_GEOCODE_BYTES: u64 = 256 * 1024;
const TILE_ID_BASE: u32 = 0x8200_0000;
/// Decoded tiles held in memory (256 KB each); the rest come back from the disk cache.
const MAX_MEM_TILES: usize = 96;

pub trait MapBackend: Send + Sync {
    fn fetch_tile(&self, key: TileKey, cancel: &CancelToken) -> Result<Vec<u8>, String>;
    fn geocode(&self, query: &str, cancel: &CancelToken) -> Result<Option<MapLocation>, String>;
}

pub struct HttpMapBackend;

impl MapBackend for HttpMapBackend {
    fn fetch_tile(&self, key: TileKey, cancel: &CancelToken) -> Result<Vec<u8>, String> {
        fetch::get_bytes(&key.url(), MAX_TILE_BYTES, cancel)
    }

    fn geocode(&self, query: &str, cancel: &CancelToken) -> Result<Option<MapLocation>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let body = fetch::get_bytes(&nominatim_url(trimmed), MAX_GEOCODE_BYTES, cancel)?;
        parse_nominatim(&body)
    }
}

pub fn geocode_blocking(query: &str, cancel: &CancelToken) -> Result<Option<MapLocation>, String> {
    HttpMapBackend.geocode(query, cancel)
}

pub struct State {
    pub core: MapState,
    pub search: TextBox,
}

impl Default for State {
    fn default() -> Self {
        Self {
            core: MapState::default_kyiv(),
            search: TextBox::from_text("Kyiv"),
        }
    }
}

#[derive(Default)]
pub struct MapOutcome {
    pub geocode: Option<String>,
    pub need_tiles: Vec<TileKey>,
    pub open_url: Option<String>,
    pub changed: bool,
}

pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("map_tiles")
}

pub fn enforce_cache_cap(dir: &Path, cap_bytes: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let Ok(meta) = item.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        entries.push(CachedFileMeta {
            name,
            size: meta.len(),
            mtime_secs,
        });
    }
    for victim in plan_cache_eviction(entries, cap_bytes) {
        let _ = std::fs::remove_file(dir.join(victim));
    }
}

pub fn load_or_fetch_tile(
    cache_root: &Path,
    cap_bytes: u64,
    key: TileKey,
    backend: &dyn MapBackend,
    cancel: &CancelToken,
) -> Result<Vec<u8>, String> {
    let path = cache_root.join(key.cache_rel_path());
    if let Ok(bytes) = std::fs::read(&path) {
        if !bytes.is_empty() {
            return Ok(bytes);
        }
    }
    let bytes = backend.fetch_tile(key, cancel)?;
    if !bytes.is_empty() && std::fs::create_dir_all(cache_root).is_ok() {
        let tmp = cache_root.join(format!("{}.tmp", key.cache_rel_path()));
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
        enforce_cache_cap(cache_root, cap_bytes);
    }
    Ok(bytes)
}

pub enum HostMsg {
    Tile { key: TileKey, bytes: Result<Vec<u8>, String> },
    Geocode { seq: u32, result: Result<Option<MapLocation>, String> },
}

pub struct MapHost {
    cache_root: PathBuf,
    cap_bytes: u64,
    backend: Arc<dyn MapBackend>,
    tx: Sender<HostMsg>,
    rx: Receiver<HostMsg>,
    in_flight_tiles: HashSet<TileKey>,
    geo_cancel: Option<CancelToken>,
    /// Number of the newest search: replies to older ones are dropped.
    geo_seq: u32,
    /// Tiles in memory, oldest first.
    loaded: VecDeque<TileKey>,
    tile_ids: HashMap<TileKey, ImageId>,
    next_id: u32,
}

impl MapHost {
    pub fn new(data_dir: &Path) -> Self {
        Self::with_backend(cache_dir(data_dir), DEFAULT_CACHE_CAP_BYTES, Arc::new(HttpMapBackend))
    }

    pub fn with_backend(cache_root: PathBuf, cap_bytes: u64, backend: Arc<dyn MapBackend>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            cache_root,
            cap_bytes,
            backend,
            tx,
            rx,
            in_flight_tiles: HashSet::new(),
            geo_cancel: None,
            geo_seq: 0,
            loaded: VecDeque::new(),
            tile_ids: HashMap::new(),
            next_id: TILE_ID_BASE,
        }
    }

    pub fn tile_ids(&self) -> &HashMap<TileKey, ImageId> {
        &self.tile_ids
    }

    pub fn request_tiles(&mut self, keys: Vec<TileKey>, state: &MapState) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        for key in keys {
            if self.tile_ids.contains_key(&key) || self.in_flight_tiles.contains(&key) {
                continue;
            }
            if state.failed_tiles.get(&key).is_some_and(|t| now.saturating_sub(*t) < 20) {
                continue;
            }
            if self.in_flight_tiles.len() >= 16 {
                break;
            }
            self.in_flight_tiles.insert(key);
            let cache_root = self.cache_root.clone();
            let cap = self.cap_bytes;
            let backend = self.backend.clone();
            let tx = self.tx.clone();
            let spawned = std::thread::Builder::new().name("echo-map-tile".into()).spawn(move || {
                let res = load_or_fetch_tile(&cache_root, cap, key, &*backend, &CancelToken::new());
                let _ = tx.send(HostMsg::Tile { key, bytes: res });
                uiloop::post(LoopEvent::WorkerReady);
            });
            if spawned.is_err() {
                self.in_flight_tiles.remove(&key);
            }
        }
    }

    pub fn geocode(&mut self, query: String) {
        if let Some(prev) = self.geo_cancel.take() {
            prev.cancel();
        }
        let cancel = CancelToken::new();
        self.geo_cancel = Some(cancel.clone());
        self.geo_seq = self.geo_seq.wrapping_add(1);
        let seq = self.geo_seq;
        let backend = self.backend.clone();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("echo-map-geo".into()).spawn(move || {
            let res = backend.geocode(&query, &cancel);
            let _ = tx.send(HostMsg::Geocode { seq, result: res });
            uiloop::post(LoopEvent::WorkerReady);
        });
    }

    /// Drops the decoded tiles (the window is hidden).
    pub fn release(&mut self, images: &mut HashMap<ImageId, echo_gfx::Image>) {
        self.tile_ids.clear();
        self.loaded.clear();
        images.clear();
    }

    pub fn poll(&mut self, state: &mut MapState, images: &mut HashMap<ImageId, echo_gfx::Image>) -> bool {
        let mut changed = false;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        for msg in self.rx.try_iter() {
            match msg {
                HostMsg::Tile { key, bytes } => {
                    self.in_flight_tiles.remove(&key);
                    match bytes {
                        Ok(raw) => match echo_gfx::Image::decode(&raw, None) {
                            Ok(img) => {
                                let id = ImageId(self.next_id);
                                self.next_id = self.next_id.wrapping_add(1);
                                self.tile_ids.insert(key, id);
                                images.insert(id, img);
                                self.loaded.push_back(key);
                                while self.loaded.len() > MAX_MEM_TILES {
                                    let old = self.loaded.pop_front().and_then(|k| self.tile_ids.remove(&k));
                                    if let Some(old) = old {
                                        images.remove(&old);
                                    }
                                }
                                changed = true;
                            }
                            Err(e) => {
                                warn!("map tile decode: {e}");
                                state.failed_tiles.insert(key, now);
                            }
                        },
                        Err(_) => {
                            state.failed_tiles.insert(key, now);
                        }
                    }
                }
                HostMsg::Geocode { seq, result: res } => {
                    if seq != self.geo_seq {
                        continue;
                    }
                    state.loading = false;
                    match res {
                        Ok(Some(loc)) => {
                            state.apply_location(loc);
                        }
                        Ok(None) => {
                            state.error = Some(tr("Location not found").into());
                        }
                        Err(e) => {
                            state.error = Some(e);
                        }
                    }
                    changed = true;
                }
            }
        }
        changed
    }
}

struct Colors {
    surface0: Color,
    surface1: Color,
    map_bg: Color,
    grid_line: Color,
    border: Color,
    ink1: Color,
    ink4: Color,
    ink5: Color,
    red: Color,
    red_hover: Color,
    white: Color,
}

impl Colors {
    fn of(t: &Theme) -> Self {
        let dark = t.kind != ThemeKind::Light;
        let tint = if dark { Color::hex(0xffffff, 1.0) } else { Color::hex(0x18181b, 1.0) };
        Self {
            surface0: if dark { Color::hex(0x121214, 1.0) } else { t.bar_bg },
            surface1: if dark { Color::hex(0x19191b, 1.0) } else { t.card },
            map_bg: if dark { Color::hex(0x1a1d24, 1.0) } else { Color::hex(0xe5e7eb, 1.0) },
            grid_line: tint.with_alpha(0.05),
            border: tint.with_alpha(0.12),
            ink1: if dark { Color::hex(0xf5f5f5, 1.0) } else { t.text_strong },
            ink4: if dark { Color::hex(0xa3a3a3, 1.0) } else { t.text_dim },
            ink5: if dark { Color::hex(0x737373, 1.0) } else { t.text_faint },
            red: Color::hex(0xe11d48, 1.0),
            red_hover: Color::hex(0xbe123c, 1.0),
            white: Color::hex(0xffffff, 1.0),
        }
    }
}

fn text_style(size: f32, weight: u16, mono: bool) -> TextStyle {
    TextStyle { size, weight, mono }
}

pub fn view<M: Clone>(
    ui: &mut Ui<'_, M>,
    state: &mut State,
    tile_ids: &HashMap<TileKey, ImageId>,
    area: Rect,
    take_focus: bool,
    noop: M,
) -> MapOutcome {
    let c = Colors::of(ui.theme());
    let mut out = MapOutcome::default();

    let pad = 16.0;
    let inner_w = (area.w - 2.0 * pad).max(200.0);
    let x0 = area.x + pad;
    let mut y = area.y + 14.0;

    let search_h = 36.0;
    let btn_w = 88.0;
    let field_rect = Rect::new(x0, y, (inner_w - btn_w - 8.0).max(80.0), search_h);
    let btn_rect = Rect::new(field_rect.right() + 8.0, y, btn_w, search_h);

    ui.fill(field_rect, 10.0, c.surface1);
    ui.stroke(field_rect, 10.0, 1.0, c.border);
    let field_resp = ui.text_field_at(field_rect, tr("Search city or place..."), &mut state.search, "");
    if state.search.text().is_empty() {
        let ph = Rect::new(field_rect.x + 12.0, field_rect.y, field_rect.w - 24.0, field_rect.h);
        ui.draw_text(
            tr("Search city or place..."),
            ph,
            &text_style(12.5, 400, false),
            c.ink5,
            TextOpts::default(),
        );
    }
    if let Some(id) = field_resp.response.id.filter(|_| take_focus) {
        ui.request_focus(id);
    }

    let search_id = ui.make_id("map-search-btn");
    let search_r = ui.widget(search_id, btn_rect, Spec::clickable(Role::Button, tr("Search"), noop.clone()));
    ui.fill(btn_rect, 10.0, if search_r.hovered { c.red_hover } else { c.red });
    ui.draw_text(
        tr("Search"),
        btn_rect,
        &text_style(12.5, 600, false),
        c.white,
        TextOpts {
            align: TextAlign::Center,
            ellipsis: true,
        },
    );

    if field_resp.submitted || search_r.clicked {
        let q = state.search.text().trim().to_string();
        if !q.is_empty() {
            state.core.query = q.clone();
            state.core.loading = true;
            state.core.error = None;
            out.geocode = Some(q);
            out.changed = true;
        }
    }

    y += search_h + 10.0;

    if state.core.loading || state.core.error.is_some() {
        let status_r = Rect::new(x0, y, inner_w, 20.0);
        let msg = state
            .core
            .error
            .as_deref()
            .unwrap_or_else(|| tr("Searching..."));
        let col = if state.core.error.is_some() { c.red } else { c.ink4 };
        ui.draw_text(msg, status_r, &text_style(11.5, 500, false), col, TextOpts::default());
        y += 24.0;
    }

    let footer_h = 48.0;
    let map_h = (area.bottom() - y - footer_h - 14.0).max(160.0);
    let viewport = Rect::new(x0, y, inner_w, map_h);
    let vp_id = ui.make_id("map-viewport");
    let mut vp_spec = Spec::focusable(Role::Pane, tr("Map"));
    vp_spec.draggable = true;
    vp_spec.scroll = true;
    vp_spec.opaque = true;
    vp_spec.cursor = Cursor::Move;
    ui.widget(vp_id, viewport, vp_spec);

    ui.fill(viewport, 12.0, c.map_bg);
    ui.clip(viewport, 12.0, |ui| {
        let placements = visible_tiles(
            state.core.center_lat,
            state.core.center_lon,
            state.core.zoom,
            viewport.w,
            viewport.h,
        );
        for t in &placements {
            let rect = Rect::new(
                viewport.x + t.screen_x,
                viewport.y + t.screen_y,
                t.size,
                t.size,
            );
            if let Some(&id) = tile_ids.get(&t.key) {
                ui.image(id, rect);
            } else {
                if t.key.layer == TileLayer::Base {
                    ui.stroke(rect, 0.0, 1.0, c.grid_line);
                }
                if !out.need_tiles.contains(&t.key) {
                    out.need_tiles.push(t.key);
                }
            }
        }

        if let Some((pin_lat, pin_lon)) = state.core.pin {
            let (px, py) = pin_screen_pos(
                state.core.center_lat,
                state.core.center_lon,
                state.core.zoom,
                pin_lat,
                pin_lon,
                viewport.w,
                viewport.h,
            );
            let cx = viewport.x + px;
            let cy = viewport.y + py;
            if cx >= viewport.x - 20.0
                && cx <= viewport.right() + 20.0
                && cy >= viewport.y - 20.0
                && cy <= viewport.bottom() + 20.0
            {
                let halo = Rect::new(cx - 12.0, cy - 12.0, 24.0, 24.0);
                ui.fill(halo, 12.0, c.red.with_alpha(0.28));
                let outer = Rect::new(cx - 8.0, cy - 8.0, 16.0, 16.0);
                ui.fill(outer, 8.0, c.red);
                ui.stroke(outer, 8.0, 2.0, c.white);
                let dot = Rect::new(cx - 3.0, cy - 3.0, 6.0, 6.0);
                ui.fill(dot, 3.0, c.white);
            }
        }

        let attr_w = ui.measure(ATTRIBUTION, &text_style(9.5, 400, false)).x + 14.0;
        let attr_r = Rect::new(viewport.right() - attr_w - 6.0, viewport.bottom() - 22.0, attr_w, 16.0);
        ui.fill(attr_r, 4.0, c.surface0.with_alpha(0.75));
        ui.draw_text(
            ATTRIBUTION,
            attr_r,
            &text_style(9.5, 400, false),
            c.ink4,
            TextOpts {
                align: TextAlign::Center,
                ellipsis: false,
            },
        );
    });
    ui.stroke(viewport, 12.0, 1.0, c.border);

    let zoom_in_r = Rect::new(viewport.right() - 42.0, viewport.y + 12.0, 30.0, 30.0);
    let zoom_out_r = Rect::new(zoom_in_r.x, zoom_in_r.bottom() + 4.0, 30.0, 30.0);
    let zi_id = ui.make_id("map-zoom-in");
    let zo_id = ui.make_id("map-zoom-out");
    let zi_resp = ui.widget(zi_id, zoom_in_r, Spec::clickable(Role::Button, tr("Zoom in"), noop.clone()));
    let zo_resp = ui.widget(zo_id, zoom_out_r, Spec::clickable(Role::Button, tr("Zoom out"), noop.clone()));
    for (r, label, resp) in [(zoom_in_r, "+", &zi_resp), (zoom_out_r, "\u{2212}", &zo_resp)] {
        ui.fill(r, 8.0, if resp.hovered { c.surface1 } else { c.surface0.with_alpha(0.92) });
        ui.stroke(r, 8.0, 1.0, c.border);
        ui.draw_text(
            label,
            r,
            &text_style(16.0, 700, false),
            c.ink1,
            TextOpts {
                align: TextAlign::Center,
                ellipsis: false,
            },
        );
    }

    let mut zoom_delta: i8 = 0;
    let mut wheel_anchor = Point::default();
    for ev in ui.events() {
        match ev {
            Event::DragStart { id, .. } if *id == vp_id => {
                state.core.drag_start_center = Some((state.core.center_lat, state.core.center_lon));
            }
            Event::DragMove { id, delta, .. } if *id == vp_id => {
                if let Some((slat, slon)) = state.core.drag_start_center {
                    let (lat, lon) = pan_center(
                        slat,
                        slon,
                        state.core.zoom,
                        f64::from(delta.x),
                        f64::from(delta.y),
                    );
                    state.core.center_lat = lat;
                    state.core.center_lon = lon;
                    out.changed = true;
                }
            }
            Event::DragEnd { id, .. } | Event::DragCancel { id } if *id == vp_id => {
                state.core.drag_start_center = None;
            }
            Event::Scroll { id, delta } if *id == vp_id && delta.y != 0.0 => {
                zoom_delta = if delta.y > 0.0 { 1 } else { -1 };
                if let Some(p) = ui.input().pointer {
                    wheel_anchor = Point::new(p.x - viewport.center().x, p.y - viewport.center().y);
                }
            }
            _ => {}
        }
    }
    if zi_resp.clicked {
        state.core.zoom_step(1, 0.0, 0.0);
        out.changed = true;
    } else if zo_resp.clicked {
        state.core.zoom_step(-1, 0.0, 0.0);
        out.changed = true;
    } else if zoom_delta != 0 {
        state.core.zoom_step(zoom_delta, f64::from(wheel_anchor.x), f64::from(wheel_anchor.y));
        out.changed = true;
    }

    let bar_y = viewport.bottom() + 10.0;
    let bar_rect = Rect::new(x0, bar_y, inner_w, 40.0);
    ui.fill(bar_rect, 12.0, c.surface1);
    ui.stroke(bar_rect, 12.0, 1.0, c.border);

    let gmaps_w = 112.0;
    let gmaps_r = Rect::new(bar_rect.right() - gmaps_w - 6.0, bar_rect.y + 6.0, gmaps_w, 28.0);
    let coords = state.core.active_coords();
    let coords_text = format_coords(coords.0, coords.1);
    let coords_w = (ui.measure(&coords_text, &text_style(11.0, 500, true)).x + 16.0).min(130.0);
    let coords_r = Rect::new(gmaps_r.x - coords_w - 8.0, bar_rect.y + 8.0, coords_w, 24.0);
    let place_r = Rect::new(bar_rect.x + 12.0, bar_rect.y, (coords_r.x - bar_rect.x - 18.0).max(40.0), 40.0);

    ui.draw_text(
        &state.core.location_name,
        place_r,
        &text_style(12.5, 600, false),
        c.ink1,
        TextOpts::default(),
    );
    ui.fill(coords_r, 6.0, c.surface0);
    ui.stroke(coords_r, 6.0, 1.0, c.border);
    ui.draw_text(
        &coords_text,
        coords_r,
        &text_style(11.0, 500, true),
        c.ink4,
        TextOpts {
            align: TextAlign::Center,
            ellipsis: false,
        },
    );

    let gmaps_id = ui.make_id("map-google-maps");
    let gmaps_resp = ui.widget(gmaps_id, gmaps_r, Spec::clickable(Role::Button, tr("Google Maps"), noop));
    ui.fill(gmaps_r, 8.0, if gmaps_resp.hovered { c.border } else { c.surface0 });
    ui.stroke(gmaps_r, 8.0, 1.0, c.border);
    ui.draw_text(
        tr("Google Maps"),
        gmaps_r,
        &text_style(11.5, 600, false),
        c.ink1,
        TextOpts {
            align: TextAlign::Center,
            ellipsis: true,
        },
    );
    if gmaps_resp.clicked {
        out.open_url = Some(google_maps_url(coords.0, coords.1));
    }

    out
}

pub fn fake_tiles(state: &MapState, w: f32, h: f32) -> (HashMap<TileKey, ImageId>, HashMap<ImageId, echo_gfx::Image>) {
    let mut ids = HashMap::new();
    let mut images = HashMap::new();
    let mut next_id = TILE_ID_BASE;
    for t in visible_tiles(state.center_lat, state.center_lon, state.zoom, w, h) {
        if t.key.layer == TileLayer::Reference {
            continue;
        }
        let mut pixels = vec![0u8; 256 * 256 * 4];
        for py in 0..256u32 {
            for px in 0..256u32 {
                let off = ((py * 256 + px) * 4) as usize;
                let road = px % 64 == 0 || py % 48 == 0 || ((px + py + t.key.x * 13) % 120 == 0);
                let major = (px + t.key.y * 17) % 128 < 2;
                let [r, g, b] = if major {
                    [58u8, 63, 74]
                } else if road {
                    [44, 48, 56]
                } else {
                    [28, 31, 38]
                };
                pixels[off..off + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        let id = ImageId(next_id);
        next_id += 1;
        ids.insert(t.key, id);
        images.insert(id, echo_gfx::Image::from_pbgra(256, 256, pixels));
    }
    (ids, images)
}

pub fn render(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let mut state = State::default();
    let (w, h) = (460.0, 560.0);
    let bounds = Rect::new(0.0, 0.0, w, h);
    let (tile_ids, images) = fake_tiles(&state.core, w - 32.0, h - 120.0);
    let bg = theme.popup_solid;
    let bytes = echo_gfx::render_png(w, h, scale, None, |p| {
        let all = echo_gfx::Rect::new(0.0, 0.0, w, h);
        p.fill_rounded_rect(all, 0.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
        let mut canvas = PainterCanvas::new(p).with_images(&images);
        let mut session = Session::<()>::new();
        for _ in 0..2 {
            let events = session.step(&Input::default());
            let mut rec = echo_ui::RecordingCanvas::new();
            session.paint(&mut rec, theme, scale, &Input::default(), &events, bounds, |ui| {
                view(ui, &mut state, &tile_ids, bounds, false, ());
            });
        }
        session.paint(&mut canvas, theme, scale, &Input::default(), &[], bounds, |ui| {
            view(ui, &mut state, &tile_ids, bounds, false, ());
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::widgets::map::{DEFAULT_LAT, DEFAULT_LON, DEFAULT_ZOOM};
    use echo_ui::{Button, Input, Point, RecordingCanvas, Session};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    struct FakeBackend {
        tile_calls: AtomicUsize,
        geo_calls: Mutex<Vec<String>>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self {
                tile_calls: AtomicUsize::new(0),
                geo_calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl MapBackend for FakeBackend {
        fn fetch_tile(&self, _key: TileKey, _cancel: &CancelToken) -> Result<Vec<u8>, String> {
            self.tile_calls.fetch_add(1, Ordering::Relaxed);
            Ok(vec![1, 2, 3, 4])
        }

        fn geocode(&self, query: &str, _cancel: &CancelToken) -> Result<Option<MapLocation>, String> {
            if let Ok(mut g) = self.geo_calls.lock() {
                g.push(query.to_string());
            }
            Ok(Some(MapLocation {
                lat: 49.8397,
                lon: 24.0297,
                display_name: "Lviv, Ukraine".into(),
            }))
        }
    }

    fn paint_step(
        session: &mut Session<()>,
        state: &mut State,
        tile_ids: &HashMap<TileKey, ImageId>,
        input: &Input,
    ) -> MapOutcome {
        let bounds = Rect::new(0.0, 0.0, 460.0, 560.0);
        let theme = Theme::dark();
        let events = session.step(input);
        let mut canvas = RecordingCanvas::new();
        let mut out = MapOutcome::default();
        session.paint(&mut canvas, &theme, 1.0, input, &events, bounds, |ui| {
            out = view(ui, state, tile_ids, bounds, false, ());
        });
        out
    }

    #[test]
    fn wheel_zoom_drag_pan_search_and_google_maps_url() {
        let mut state = State::default();
        let tiles = HashMap::new();
        let mut session = Session::new();

        let initial = paint_step(&mut session, &mut state, &tiles, &Input::default());
        assert!(!initial.need_tiles.is_empty());

        let vp_center = Point::new(230.0, 300.0);
        let mut wheel = Input::at(vp_center);
        wheel.wheel = Point::new(0.0, 1.0);
        let zoomed = paint_step(&mut session, &mut state, &tiles, &wheel);
        assert!(zoomed.changed);
        assert_eq!(state.core.zoom, DEFAULT_ZOOM + 1);

        let down = Input::at(vp_center).press(Button::Left);
        paint_step(&mut session, &mut state, &tiles, &down);
        let drag = Input::at(Point::new(280.0, 340.0)).hold(Button::Left);
        paint_step(&mut session, &mut state, &tiles, &drag);
        let drag2 = Input::at(Point::new(290.0, 350.0)).hold(Button::Left);
        let moved = paint_step(&mut session, &mut state, &tiles, &drag2);
        assert!(moved.changed);
        assert!((state.core.center_lat - DEFAULT_LAT).abs() > 1e-4);
        assert!((state.core.center_lon - DEFAULT_LON).abs() > 1e-4);
        let up = Input::at(Point::new(290.0, 350.0)).release(Button::Left);
        paint_step(&mut session, &mut state, &tiles, &up);

        let gm_pt = Point::new(382.0, 526.0);
        paint_step(&mut session, &mut state, &tiles, &Input::at(gm_pt).press(Button::Left));
        let gm_out = paint_step(&mut session, &mut state, &tiles, &Input::at(gm_pt).release(Button::Left));
        assert!(gm_out.open_url.as_deref().is_some_and(|u| u.starts_with("https://www.google.com/maps/search/")));
    }

    #[test]
    fn tile_cache_hits_disk_and_enforces_cap() {
        let dir = std::env::temp_dir().join(format!("echo-map-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backend = FakeBackend::new();
        let cancel = CancelToken::new();
        let k1 = TileKey { layer: TileLayer::Base, z: 13, x: 1, y: 1 };
        let k2 = TileKey { layer: TileLayer::Base, z: 13, x: 2, y: 1 };
        let k3 = TileKey { layer: TileLayer::Base, z: 13, x: 3, y: 1 };

        let b1 = load_or_fetch_tile(&dir, 8, k1, &backend, &cancel).expect("t1");
        assert_eq!(b1, vec![1, 2, 3, 4]);
        let b1_cached = load_or_fetch_tile(&dir, 8, k1, &backend, &cancel).expect("t1 cached");
        assert_eq!(b1_cached, vec![1, 2, 3, 4]);
        assert_eq!(backend.tile_calls.load(Ordering::Relaxed), 1);

        let _ = load_or_fetch_tile(&dir, 8, k2, &backend, &cancel).expect("t2");
        let _ = load_or_fetch_tile(&dir, 8, k3, &backend, &cancel).expect("t3");
        let total: u64 = std::fs::read_dir(&dir)
            .expect("rd")
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        assert!(total <= 8, "cache total {total} exceeded cap 8");
        let loc = backend.geocode("Lviv", &cancel).expect("geo").expect("loc");
        assert_eq!(loc.display_name, "Lviv, Ukraine");
        assert_eq!(backend.geo_calls.lock().expect("lock").as_slice(), &["Lviv"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
