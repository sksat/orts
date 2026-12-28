//! Texture serving: embedded 2K textures + on-demand high-resolution download.
//!
//! 2K textures for all bodies are compiled into the binary via `include_bytes!`.
//! Higher resolutions are downloaded from NASA/USGS in the background on server
//! start, converted/resized, and cached as JPEG under the system temp dir.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::{broadcast, mpsc};

use axum::body::Body;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use image::ImageReader;
use image::imageops::FilterType;

// Embedded 2K textures (NASA/USGS public domain)

struct EmbeddedTexture {
    filename: &'static str,
    data: &'static [u8],
}

// 2K textures are copied from viewer/public/textures/ into cli/textures/
// by build.rs at workspace build time. On crates.io installs, cli/textures/
// is already bundled in the tarball. CARGO_MANIFEST_DIR-based paths avoid
// fragile relative path counting and work in both contexts.
// See cli/build.rs for the full rationale.
const EMBEDDED: &[EmbeddedTexture] = &[
    EmbeddedTexture {
        filename: "earth_2k.jpg",
        data: include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/textures/earth_2k.jpg"
        )),
    },
    EmbeddedTexture {
        filename: "earth_night_2k.jpg",
        data: include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/textures/earth_night_2k.jpg"
        )),
    },
    EmbeddedTexture {
        filename: "moon.jpg",
        data: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/textures/moon.jpg")),
    },
    EmbeddedTexture {
        filename: "mars.jpg",
        data: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/textures/mars.jpg")),
    },
    EmbeddedTexture {
        filename: "sun.jpg",
        data: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/textures/sun.jpg")),
    },
];

// Download sources for high-resolution textures

/// A source image and the places that serve it.
struct Source {
    /// Width×height of the original. A host that moved its files may answer 200
    /// with a preview, which this tells apart from the original.
    size: (u32, u32),
    /// Tried in order until one serves the image at `size`.
    urls: &'static [&'static str],
}

/// A texture that needs to be downloaded and possibly resized.
struct DownloadTask {
    filename: &'static str,
    source: Source,
    /// Target width×height. `None` means convert to JPEG at original resolution.
    resize: Option<(u32, u32)>,
}

/// A group of textures sharing the same source download.
struct DownloadGroup {
    /// Human-readable description for logging.
    label: &'static str,
    source: Source,
    /// Tasks to produce from this single download.
    tasks: &'static [GroupTask],
}

struct GroupTask {
    filename: &'static str,
    resize: Option<(u32, u32)>,
}

// Earth day textures: single 21600×10800 source → 4k/8k/16k
static EARTH_DAY: DownloadGroup = DownloadGroup {
    label: "Blue Marble day (21600×10800)",
    source: Source {
        size: (21600, 10800),
        // eoimages.gsfc.nasa.gov has been unreachable since 2026-11.
        urls: &[
            "https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-topography-bathymetry/december/world.topo.bathy.200412.3x21600x10800.jpg",
            "https://eoimages.gsfc.nasa.gov/images/imagerecords/73000/73909/world.topo.bathy.200412.3x21600x10800.jpg",
        ],
    },
    tasks: &[
        GroupTask {
            filename: "earth_4k.jpg",
            resize: Some((4096, 2048)),
        },
        GroupTask {
            filename: "earth_8k.jpg",
            resize: Some((8192, 4096)),
        },
        GroupTask {
            filename: "earth_16k.jpg",
            resize: Some((16384, 8192)),
        },
    ],
};

// Earth night: low-res source for 4k
static EARTH_NIGHT_LOW: DownloadTask = DownloadTask {
    filename: "earth_night_4k.jpg",
    source: Source {
        size: (3600, 1800),
        urls: &[
            "https://assets.science.nasa.gov/content/dam/science/esd/eo/images/imagerecords/144000/144898/BlackMarble_2016_01deg.jpg",
        ],
    },
    resize: Some((4096, 2048)),
};

// Earth night: high-res source for 8k/16k
static EARTH_NIGHT_HIGH: DownloadGroup = DownloadGroup {
    label: "Black Marble night (13500×6750)",
    source: Source {
        size: (13500, 6750),
        urls: &[
            "https://assets.science.nasa.gov/content/dam/science/esd/eo/images/imagerecords/144000/144898/BlackMarble_2016_3km.jpg",
        ],
    },
    tasks: &[
        GroupTask {
            filename: "earth_night_8k.jpg",
            resize: Some((8192, 4096)),
        },
        GroupTask {
            filename: "earth_night_16k.jpg",
            resize: Some((16384, 8192)),
        },
    ],
};

// The Moon and the Sun: the former svs.gsfc.nasa.gov/vis/ URLs answer 200 with
// a 1280px preview.

// Moon: NASA provides pre-rendered TIFFs per resolution → just convert to JPEG
static MOON_DOWNLOADS: &[DownloadTask] = &[
    DownloadTask {
        filename: "moon_4k.jpg",
        source: Source {
            size: (4096, 2048),
            urls: &[
                "https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/lroc_color_poles_4k.tif",
            ],
        },
        resize: None,
    },
    DownloadTask {
        filename: "moon_8k.jpg",
        source: Source {
            size: (8192, 4096),
            urls: &[
                "https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/lroc_color_poles_8k.tif",
            ],
        },
        resize: None,
    },
    DownloadTask {
        filename: "moon_16k.jpg",
        source: Source {
            size: (16384, 8192),
            urls: &[
                "https://assets.science.nasa.gov/content/dam/science/cds/svs/a000000/a004700/a004720/lroc_color_poles_16k.tif",
            ],
        },
        resize: None,
    },
];

// Mars: ~1.1GB GeoTIFF → 4k/8k/16k (928m/pixel, 23040×11520)
static MARS: DownloadGroup = DownloadGroup {
    label: "Mars Viking MDIM 2.1 colorized (23040×11520, ~1.1GB)",
    source: Source {
        size: (23040, 11520),
        urls: &[
            "https://planetarymaps.usgs.gov/mosaic/Mars_Viking_MDIM21_ClrMosaic_global_928m.tif",
        ],
    },
    tasks: &[
        GroupTask {
            filename: "mars_4k.jpg",
            resize: Some((4096, 2048)),
        },
        GroupTask {
            filename: "mars_8k.jpg",
            resize: Some((8192, 4096)),
        },
        GroupTask {
            filename: "mars_16k.jpg",
            resize: Some((16384, 8192)),
        },
    ],
};

// Sun: ~4k TIFF → 4k JPEG
static SUN: DownloadTask = DownloadTask {
    filename: "sun_4k.jpg",
    source: Source {
        size: (4104, 2304),
        urls: &[
            "https://assets.science.nasa.gov/content/dam/science/cds/svs/a030000/a030300/a030362/euvi_aia304_2012_carrington.tif",
        ],
    },
    resize: Some((4096, 2048)),
};

// TextureCache

pub struct TextureCache {
    embedded: HashMap<&'static str, &'static [u8]>,
    cache_dir: PathBuf,
}

impl TextureCache {
    pub fn new() -> Self {
        // Not a literal /tmp: this path has to resolve on Windows too. Nothing
        // here depends on the location being memory-backed.
        // `textures`, without a version, may hold previews cached as originals.
        let cache_dir = std::env::temp_dir().join("orts").join("textures-v2");
        let mut embedded = HashMap::new();
        for tex in EMBEDDED {
            embedded.insert(tex.filename, tex.data);
        }
        Self {
            embedded,
            cache_dir,
        }
    }

    /// Look up a texture by filename: first embedded, then cache directory.
    pub fn get(&self, filename: &str) -> Option<TextureData> {
        // 1. Embedded textures
        if let Some(&data) = self.embedded.get(filename) {
            return Some(TextureData::Embedded(data));
        }
        // 2. Cached on disk
        let path = self.cache_dir.join(filename);
        if path.is_file() {
            return Some(TextureData::Cached(path));
        }
        None
    }
}

pub enum TextureData {
    Embedded(&'static [u8]),
    Cached(PathBuf),
}

// axum handler

pub async fn texture_handler(
    AxumPath(filename): AxumPath<String>,
    State(cache): State<Arc<TextureCache>>,
) -> Response {
    let mut resp = match cache.get(&filename) {
        Some(TextureData::Embedded(data)) => {
            let mut resp = (StatusCode::OK, Body::from(data)).into_response();
            resp.headers_mut()
                .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400, immutable"),
            );
            resp
        }
        Some(TextureData::Cached(path)) => match tokio::fs::read(&path).await {
            Ok(data) => {
                let mut resp = (StatusCode::OK, Body::from(data)).into_response();
                resp.headers_mut()
                    .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
                resp.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=86400"),
                );
                resp
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        None => StatusCode::NOT_FOUND.into_response(),
    };
    // Allow cross-origin requests so the Vite dev server can fetch textures.
    resp.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    resp
}

// Background downloader

/// Channel sender for requesting texture downloads for bodies in the simulation.
pub type TextureRequestSender = mpsc::Sender<Vec<String>>;

/// Spawn a long-lived texture downloader that downloads high-res textures
/// on demand when notified of body names via the returned channel.
///
/// When downloads for a body complete, broadcasts a `textures_ready` message
/// to all connected WebSocket clients via `ws_tx`.
pub fn spawn_texture_downloader(
    cache: Arc<TextureCache>,
    ws_tx: broadcast::Sender<String>,
) -> TextureRequestSender {
    let (tx, mut rx) = mpsc::channel::<Vec<String>>(8);

    // Headless/e2e runs can opt out of fetching the high-res source textures
    // (the Earth source alone is 21600×10800). Downloading and decoding them
    // competes for CPU with the simulation loop, which makes timing-sensitive
    // e2e tests flaky, so those tests set ORTS_DISABLE_TEXTURE_DOWNLOAD=1.
    // Embedded 2k textures are still served regardless of this flag.
    if std::env::var_os("ORTS_DISABLE_TEXTURE_DOWNLOAD").is_some() {
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        return tx;
    }

    tokio::spawn(async move {
        let dir = &cache.cache_dir;
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!("Failed to create texture cache dir {}: {e}", dir.display());
            return;
        }

        let mut downloaded_bodies: HashSet<String> = HashSet::new();

        while let Some(bodies) = rx.recv().await {
            for body in bodies {
                if downloaded_bodies.contains(&body) {
                    continue;
                }
                downloaded_bodies.insert(body.clone());

                let had_work = match body.as_str() {
                    "earth" => {
                        download_group(dir, &EARTH_DAY).await;
                        download_single(dir, &EARTH_NIGHT_LOW).await;
                        download_group(dir, &EARTH_NIGHT_HIGH).await;
                        true
                    }
                    "moon" => {
                        for task in MOON_DOWNLOADS {
                            download_single(dir, task).await;
                        }
                        true
                    }
                    "mars" => {
                        download_group(dir, &MARS).await;
                        true
                    }
                    "sun" => {
                        download_single(dir, &SUN).await;
                        true
                    }
                    other => {
                        eprintln!("No high-res textures available for body: {other}");
                        false
                    }
                };

                if had_work {
                    eprintln!("Background texture downloads for {body} complete");
                    let msg = super::protocol::WsMessage::TexturesReady { body: body.clone() };
                    if let Ok(json) = serde_json::to_string(&msg) {
                        let _ = ws_tx.send(json);
                    }
                }
            }
        }
    });

    tx
}

async fn download_single(cache_dir: &Path, task: &DownloadTask) {
    let dest = cache_dir.join(task.filename);
    if dest.is_file() {
        return;
    }
    eprintln!("Downloading texture: {}...", task.filename);

    match fetch_and_process(&task.source, task.resize).await {
        Ok(jpeg_data) => match std::fs::write(&dest, &jpeg_data) {
            Ok(()) => eprintln!(
                "  {} ready ({:.1} MB)",
                task.filename,
                jpeg_data.len() as f64 / 1_048_576.0
            ),
            Err(e) => eprintln!("  Failed to write {}: {e}", task.filename),
        },
        Err(e) => eprintln!("  Failed to process {}: {e}", task.filename),
    }
}

async fn download_group(cache_dir: &Path, group: &DownloadGroup) {
    // Check if all outputs already exist
    let needed: Vec<&GroupTask> = group
        .tasks
        .iter()
        .filter(|t| !cache_dir.join(t.filename).is_file())
        .collect();

    if needed.is_empty() {
        return;
    }

    eprintln!(
        "Downloading {} for {} texture(s)...",
        group.label,
        needed.len()
    );

    // Download once
    let data = match tokio::task::spawn_blocking({
        let Source { size, urls } = group.source;
        move || fetch_source(size, urls)
    })
    .await
    {
        Ok(Ok(data)) => data,
        Ok(Err(e)) => {
            eprintln!("  Download failed: {e}");
            return;
        }
        Err(e) => {
            eprintln!("  Download task panicked: {e}");
            return;
        }
    };

    // Process each needed resolution
    for task in &needed {
        let dest = cache_dir.join(task.filename);
        match process_image_data(&data, task.resize) {
            Ok(jpeg_data) => match std::fs::write(&dest, &jpeg_data) {
                Ok(()) => eprintln!(
                    "  {} ready ({:.1} MB)",
                    task.filename,
                    jpeg_data.len() as f64 / 1_048_576.0
                ),
                Err(e) => eprintln!("  Failed to write {}: {e}", task.filename),
            },
            Err(e) => eprintln!("  Failed to process {}: {e}", task.filename),
        }
    }
}

/// Download + optionally resize, returning JPEG bytes.
async fn fetch_and_process(
    source: &Source,
    resize: Option<(u32, u32)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let Source { size, urls } = *source;
    tokio::task::spawn_blocking(move || {
        let data = fetch_source(size, urls)?;
        process_image_data(&data, resize)
    })
    .await?
}

/// Bytes of the source image, from the first URL that serves it at its size.
fn fetch_source(
    size: (u32, u32),
    urls: &[&str],
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let mut failures = Vec::new();
    for url in urls {
        match download_bytes(url).and_then(|data| check_size(&data, size).map(|()| data)) {
            Ok(data) => return Ok(data),
            Err(e) => failures.push(format!("{url}: {e}")),
        }
    }
    Err(failures.join("; ").into())
}

fn check_size(
    data: &[u8],
    (width, height): (u32, u32),
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (w, h) = ImageReader::new(Cursor::new(data))
        .with_guessed_format()?
        .into_dimensions()?;
    if (w, h) != (width, height) {
        return Err(format!("expected a {width}x{height} image, got {w}x{h}").into());
    }
    Ok(())
}

fn download_bytes(url: &str) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let resp = ureq::get(url).call()?;
    let len = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10_000_000);
    let mut data = Vec::with_capacity(len);
    resp.into_body().into_reader().read_to_end(&mut data)?;
    Ok(data)
}

fn process_image_data(
    data: &[u8],
    resize: Option<(u32, u32)>,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    reader.no_limits(); // default max_alloc (512 MiB) is too small for NASA sources
    let img = reader.decode()?;

    let img = match resize {
        Some((w, h)) => img.resize_exact(w, h, FilterType::Lanczos3),
        None => img,
    };

    let mut jpeg_buf = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 90);
    img.write_with_encoder(encoder)?;
    Ok(jpeg_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_textures_are_loaded() {
        let cache = TextureCache::new();
        assert!(cache.get("earth_2k.jpg").is_some());
        assert!(cache.get("earth_night_2k.jpg").is_some());
        assert!(cache.get("moon.jpg").is_some());
        assert!(cache.get("mars.jpg").is_some());
        assert!(cache.get("sun.jpg").is_some());
    }

    #[test]
    fn unknown_texture_returns_none() {
        let cache = TextureCache::new();
        assert!(cache.get("nonexistent.jpg").is_none());
    }

    #[test]
    fn cached_texture_returned_from_disk() {
        let cache = TextureCache::new();
        // Write a fake cached texture
        let _ = std::fs::create_dir_all(&cache.cache_dir);
        let fake_path = cache.cache_dir.join("test_cached.jpg");
        std::fs::write(&fake_path, b"\xFF\xD8\xFFfake").unwrap();

        let result = cache.get("test_cached.jpg");
        match result {
            Some(TextureData::Cached(path)) => assert_eq!(path, fake_path),
            _ => panic!("expected Cached variant with matching path"),
        }

        // Cleanup
        let _ = std::fs::remove_file(&fake_path);
    }

    #[test]
    fn embedded_data_is_valid_jpeg() {
        let cache = TextureCache::new();
        for name in &[
            "earth_2k.jpg",
            "earth_night_2k.jpg",
            "moon.jpg",
            "mars.jpg",
            "sun.jpg",
        ] {
            if let Some(TextureData::Embedded(data)) = cache.get(name) {
                // JPEG files start with FF D8 FF
                assert!(
                    data.len() > 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF,
                    "{name} is not a valid JPEG"
                );
            } else {
                panic!("{name} not found in embedded textures");
            }
        }
    }

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        image::RgbImage::new(width, height)
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new(&mut buf))
            .unwrap();
        buf
    }

    /// URL of a server that gives `status` and `body` to one request.
    fn serve_once(status: &'static str, body: Vec<u8>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/texture", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = BufReader::new(stream.try_clone().unwrap());
            for line in request.lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let len = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        });
        url
    }

    /// URL of a port nothing listens on.
    fn refused() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/texture", listener.local_addr().unwrap())
    }

    #[test]
    fn fetch_source_falls_back_to_the_url_that_serves_the_original() {
        let original = jpeg(64, 32);
        for (case, first) in [
            ("unreachable", refused()),
            ("404", serve_once("404 Not Found", jpeg(64, 32))),
            ("preview", serve_once("200 OK", jpeg(16, 8))),
            (
                "web page",
                serve_once("200 OK", b"<!doctype html>".to_vec()),
            ),
        ] {
            let second = serve_once("200 OK", original.clone());
            let data = fetch_source((64, 32), &[&first, &second])
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(data == original, "{case}: took the wrong image");
        }
    }

    #[test]
    fn fetch_source_refuses_a_preview_when_no_url_serves_the_original() {
        let preview = serve_once("200 OK", jpeg(16, 8));
        let err = fetch_source((64, 32), &[&refused(), &preview])
            .unwrap_err()
            .to_string();
        assert!(err.contains("16x8") && err.contains("64x32"), "{err}");
    }

    /// Run by hand when a source moves: `cargo test -p orts-cli -- --ignored
    /// source_urls_serve_the_originals`. Mars (1.1 GB) is left out.
    #[test]
    #[ignore = "downloads the source images from NASA"]
    fn source_urls_serve_the_originals() {
        let mut sources = vec![
            &EARTH_DAY.source,
            &EARTH_NIGHT_LOW.source,
            &EARTH_NIGHT_HIGH.source,
            &SUN.source,
        ];
        sources.extend(MOON_DOWNLOADS.iter().map(|task| &task.source));
        for source in sources {
            // Only the first URL: the later ones are for when it is down.
            fetch_source(source.size, &source.urls[..1]).unwrap();
        }
    }
}
