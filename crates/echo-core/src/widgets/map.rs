use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_LAT: f64 = 50.4501;
pub const DEFAULT_LON: f64 = 30.5234;
pub const DEFAULT_ZOOM: u8 = 13;
pub const DEFAULT_LOCATION_NAME: &str = "Kyiv, Ukraine";
pub const MIN_ZOOM: u8 = 2;
pub const MAX_ZOOM: u8 = 16;
pub const TILE_SIZE: f64 = 256.0;
pub const MAX_LAT: f64 = 85.05112878;
pub const ATTRIBUTION: &str = "© Esri, DeLorme, NAVTEQ";
pub const DEFAULT_CACHE_CAP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapLocation {
    pub lat: f64,
    pub lon: f64,
    pub display_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileLayer {
    Base,
    Reference,
}

impl TileLayer {
    pub fn cache_prefix(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Reference => "ref",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub layer: TileLayer,
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileKey {
    pub fn url(self) -> String {
        tile_url(self.layer, self.z, self.x, self.y)
    }

    pub fn cache_rel_path(self) -> String {
        format!(
            "{}_{}_{}_{}.png",
            self.layer.cache_prefix(),
            self.z,
            self.x,
            self.y
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TilePlacement {
    pub key: TileKey,
    pub screen_x: f32,
    pub screen_y: f32,
    pub size: f32,
}

pub fn clamp_lat(lat: f64) -> f64 {
    lat.clamp(-MAX_LAT, MAX_LAT)
}

pub fn wrap_lon(lon: f64) -> f64 {
    let mut x = lon;
    while x > 180.0 {
        x -= 360.0;
    }
    while x < -180.0 {
        x += 360.0;
    }
    x
}

pub fn lat_lon_to_world_px(lat: f64, lon: f64, zoom: u8) -> (f64, f64) {
    let lat = clamp_lat(lat);
    let lon = wrap_lon(lon);
    let scale = TILE_SIZE * f64::from(1u32 << zoom.min(20));
    let x = ((lon + 180.0) / 360.0) * scale;
    let sin_lat = (lat * PI / 180.0).sin();
    let y = (0.5 - ((1.0 + sin_lat) / (1.0 - sin_lat)).ln() / (4.0 * PI)) * scale;
    (x, y)
}

pub fn world_px_to_lat_lon(px_x: f64, px_y: f64, zoom: u8) -> (f64, f64) {
    let scale = TILE_SIZE * f64::from(1u32 << zoom.min(20));
    let lon = wrap_lon((px_x / scale) * 360.0 - 180.0);
    let n = PI - (2.0 * PI * px_y.clamp(0.0, scale)) / scale;
    let lat = clamp_lat((n.sinh().atan()) * 180.0 / PI);
    (lat, lon)
}

pub fn pan_center(lat: f64, lon: f64, zoom: u8, dx_px: f64, dy_px: f64) -> (f64, f64) {
    let (wx, wy) = lat_lon_to_world_px(lat, lon, zoom);
    world_px_to_lat_lon(wx - dx_px, wy - dy_px, zoom)
}

pub fn zoom_at(
    lat: f64,
    lon: f64,
    zoom: u8,
    new_zoom: u8,
    anchor_dx_from_center: f64,
    anchor_dy_from_center: f64,
) -> ((f64, f64), u8) {
    let new_zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    if new_zoom == zoom {
        return ((lat, lon), zoom);
    }
    let (cx, cy) = lat_lon_to_world_px(lat, lon, zoom);
    let (anchor_lat, anchor_lon) =
        world_px_to_lat_lon(cx + anchor_dx_from_center, cy + anchor_dy_from_center, zoom);
    let (ax, ay) = lat_lon_to_world_px(anchor_lat, anchor_lon, new_zoom);
    let next_center = world_px_to_lat_lon(ax - anchor_dx_from_center, ay - anchor_dy_from_center, new_zoom);
    (next_center, new_zoom)
}

pub fn pin_screen_pos(
    center_lat: f64,
    center_lon: f64,
    zoom: u8,
    pin_lat: f64,
    pin_lon: f64,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, zoom);
    let (px, py) = lat_lon_to_world_px(pin_lat, pin_lon, zoom);
    let sx = f64::from(viewport_w) * 0.5 + (px - cx);
    let sy = f64::from(viewport_h) * 0.5 + (py - cy);
    (sx as f32, sy as f32)
}

pub fn visible_tiles(
    center_lat: f64,
    center_lon: f64,
    zoom: u8,
    viewport_w: f32,
    viewport_h: f32,
) -> Vec<TilePlacement> {
    if viewport_w <= 0.0 || viewport_h <= 0.0 {
        return Vec::new();
    }
    let z = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let n_tiles = 1i64 << z;
    let (cx, cy) = lat_lon_to_world_px(center_lat, center_lon, z);
    let left_world = cx - f64::from(viewport_w) * 0.5;
    let top_world = cy - f64::from(viewport_h) * 0.5;
    let right_world = cx + f64::from(viewport_w) * 0.5;
    let bottom_world = cy + f64::from(viewport_h) * 0.5;

    let min_tx = (left_world / TILE_SIZE).floor() as i64;
    let max_tx = ((right_world - 0.001) / TILE_SIZE).floor() as i64;
    let min_ty = ((top_world / TILE_SIZE).floor() as i64).max(0);
    let max_ty = (((bottom_world - 0.001) / TILE_SIZE).floor() as i64).min(n_tiles - 1);

    let mut out = Vec::new();
    for layer in [TileLayer::Base, TileLayer::Reference] {
        for ty in min_ty..=max_ty {
            for tx in min_tx..=max_tx {
                let wrapped_x = tx.rem_euclid(n_tiles) as u32;
                let sx = ((tx as f64) * TILE_SIZE - left_world) as f32;
                let sy = ((ty as f64) * TILE_SIZE - top_world) as f32;
                out.push(TilePlacement {
                    key: TileKey {
                        layer,
                        z,
                        x: wrapped_x,
                        y: ty as u32,
                    },
                    screen_x: sx,
                    screen_y: sy,
                    size: TILE_SIZE as f32,
                });
            }
        }
    }
    out
}

pub fn tile_url(layer: TileLayer, z: u8, x: u32, y: u32) -> String {
    let service = match layer {
        TileLayer::Base => "World_Dark_Gray_Base",
        TileLayer::Reference => "World_Dark_Gray_Reference",
    };
    format!(
        "https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/{service}/MapServer/tile/{z}/{y}/{x}"
    )
}

pub fn google_maps_url(lat: f64, lon: f64) -> String {
    format!("https://www.google.com/maps/search/?api=1&query={lat:.6}%2C{lon:.6}")
}

pub fn google_maps_search_url(query: &str) -> String {
    let encoded = percent_encode_query(query.trim());
    format!("https://www.google.com/maps/search/?api=1&query={encoded}")
}

pub fn nominatim_url(query: &str) -> String {
    let encoded = percent_encode_query(query.trim());
    format!("https://nominatim.openstreetmap.org/search?format=json&q={encoded}&limit=1")
}

pub fn percent_encode_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Deserialize)]
struct NominatimItem {
    lat: String,
    lon: String,
    display_name: String,
}

pub fn parse_nominatim(body: &[u8]) -> Result<Option<MapLocation>, String> {
    let items: Vec<NominatimItem> =
        serde_json::from_slice(body).map_err(|e| format!("geocode parse failed: {e}"))?;
    let Some(first) = items.into_iter().next() else {
        return Ok(None);
    };
    let lat: f64 = first
        .lat
        .parse()
        .map_err(|_| "geocode returned invalid latitude".to_string())?;
    let lon: f64 = first
        .lon
        .parse()
        .map_err(|_| "geocode returned invalid longitude".to_string())?;
    if !lat.is_finite() || !lon.is_finite() {
        return Err("geocode returned non-finite coordinates".to_string());
    }
    Ok(Some(MapLocation {
        lat: clamp_lat(lat),
        lon: wrap_lon(lon),
        display_name: short_place_name(&first.display_name),
    }))
}

pub fn short_place_name(display_name: &str) -> String {
    let parts: Vec<&str> = display_name
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        format!("{}, {}", parts[0], parts[parts.len() - 1])
    } else if let Some(only) = parts.first() {
        (*only).to_string()
    } else {
        String::new()
    }
}

pub fn format_coords(lat: f64, lon: f64) -> String {
    format!("{lat:.4}, {lon:.4}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedFileMeta {
    pub name: String,
    pub size: u64,
    pub mtime_secs: u64,
}

pub fn plan_cache_eviction(mut entries: Vec<CachedFileMeta>, cap_bytes: u64) -> Vec<String> {
    let mut total: u64 = entries.iter().map(|e| e.size).sum();
    if total <= cap_bytes {
        return Vec::new();
    }
    entries.sort_by(|a, b| a.mtime_secs.cmp(&b.mtime_secs).then_with(|| a.name.cmp(&b.name)));
    let mut delete = Vec::new();
    for entry in entries {
        if total <= cap_bytes {
            break;
        }
        total = total.saturating_sub(entry.size);
        delete.push(entry.name);
    }
    delete
}

#[derive(Debug, Clone, Default)]
pub struct MapState {
    pub query: String,
    pub center_lat: f64,
    pub center_lon: f64,
    pub pin: Option<(f64, f64)>,
    pub zoom: u8,
    pub location_name: String,
    pub loading: bool,
    pub error: Option<String>,
    pub drag_start_center: Option<(f64, f64)>,
    pub failed_tiles: HashMap<TileKey, u64>,
}

impl MapState {
    pub fn default_kyiv() -> Self {
        Self {
            query: "Kyiv".to_string(),
            center_lat: DEFAULT_LAT,
            center_lon: DEFAULT_LON,
            pin: Some((DEFAULT_LAT, DEFAULT_LON)),
            zoom: DEFAULT_ZOOM,
            location_name: DEFAULT_LOCATION_NAME.to_string(),
            loading: false,
            error: None,
            drag_start_center: None,
            failed_tiles: HashMap::new(),
        }
    }

    pub fn apply_location(&mut self, loc: MapLocation) {
        self.center_lat = loc.lat;
        self.center_lon = loc.lon;
        self.pin = Some((loc.lat, loc.lon));
        self.location_name = loc.display_name;
        self.zoom = DEFAULT_ZOOM;
        self.loading = false;
        self.error = None;
    }

    pub fn active_coords(&self) -> (f64, f64) {
        self.pin.unwrap_or((self.center_lat, self.center_lon))
    }

    pub fn zoom_step(&mut self, delta: i8, anchor_dx: f64, anchor_dy: f64) {
        let next = (self.zoom as i16 + i16::from(delta)).clamp(i16::from(MIN_ZOOM), i16::from(MAX_ZOOM)) as u8;
        let ((lat, lon), z) = zoom_at(
            self.center_lat,
            self.center_lon,
            self.zoom,
            next,
            anchor_dx,
            anchor_dy,
        );
        self.center_lat = lat;
        self.center_lon = lon;
        self.zoom = z;
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator_roundtrip_kyiv() {
        let (wx, wy) = lat_lon_to_world_px(DEFAULT_LAT, DEFAULT_LON, 13);
        let (lat, lon) = world_px_to_lat_lon(wx, wy, 13);
        assert!((lat - DEFAULT_LAT).abs() < 1e-6);
        assert!((lon - DEFAULT_LON).abs() < 1e-6);
    }

    #[test]
    fn pan_and_zoom_keep_anchor_aligned() {
        let (lat, lon) = pan_center(DEFAULT_LAT, DEFAULT_LON, 13, 128.0, -64.0);
        assert!(lon < DEFAULT_LON);
        // Dragging the map up shows what lies south of the old centre.
        assert!(lat < DEFAULT_LAT);

        let ((z_lat, z_lon), z) = zoom_at(DEFAULT_LAT, DEFAULT_LON, 13, 15, 50.0, -30.0);
        assert_eq!(z, 15);
        let (ax0, ay0) = lat_lon_to_world_px(DEFAULT_LAT, DEFAULT_LON, 13);
        let (anchor_lat, anchor_lon) = world_px_to_lat_lon(ax0 + 50.0, ay0 - 30.0, 13);
        let (sx, sy) = pin_screen_pos(z_lat, z_lon, 15, anchor_lat, anchor_lon, 400.0, 300.0);
        assert!((sx - 250.0).abs() < 0.01);
        assert!((sy - 120.0).abs() < 0.01);
    }

    #[test]
    fn visible_tiles_covers_viewport_with_both_layers() {
        let tiles = visible_tiles(DEFAULT_LAT, DEFAULT_LON, 13, 400.0, 300.0);
        assert!(!tiles.is_empty());
        assert!(tiles.iter().any(|t| t.key.layer == TileLayer::Base));
        assert!(tiles.iter().any(|t| t.key.layer == TileLayer::Reference));
    }

    #[test]
    fn nominatim_and_urls() {
        let json = br#"[{"lat":"49.8397","lon":"24.0297","display_name":"Lviv, Lviv Oblast, Ukraine"}]"#;
        let loc = parse_nominatim(json).expect("valid json").expect("result");
        assert!((loc.lat - 49.8397).abs() < 1e-6);
        assert!((loc.lon - 24.0297).abs() < 1e-6);
        assert_eq!(loc.display_name, "Lviv, Ukraine");

        assert_eq!(parse_nominatim(b"[]").expect("empty"), None);
        assert!(parse_nominatim(b"not-json").is_err());

        assert_eq!(
            nominatim_url("Kyiv Ukraine"),
            "https://nominatim.openstreetmap.org/search?format=json&q=Kyiv+Ukraine&limit=1"
        );
        assert_eq!(
            google_maps_url(50.4501, 30.5234),
            "https://www.google.com/maps/search/?api=1&query=50.450100%2C30.523400"
        );
        assert_eq!(
            tile_url(TileLayer::Base, 13, 4790, 2758),
            "https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/World_Dark_Gray_Base/MapServer/tile/13/2758/4790"
        );
        assert_eq!(
            tile_url(TileLayer::Reference, 13, 4790, 2758),
            "https://server.arcgisonline.com/ArcGIS/rest/services/Canvas/World_Dark_Gray_Reference/MapServer/tile/13/2758/4790"
        );
    }

    #[test]
    fn cache_eviction_oldest_first_until_under_cap() {
        let files = vec![
            CachedFileMeta {
                name: "b.png".into(),
                size: 40,
                mtime_secs: 20,
            },
            CachedFileMeta {
                name: "a.png".into(),
                size: 50,
                mtime_secs: 10,
            },
            CachedFileMeta {
                name: "c.png".into(),
                size: 30,
                mtime_secs: 30,
            },
        ];
        assert_eq!(plan_cache_eviction(files.clone(), 120), Vec::<String>::new());
        assert_eq!(plan_cache_eviction(files, 70), vec!["a.png"]);
    }
}
