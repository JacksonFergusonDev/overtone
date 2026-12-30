//! Cached full-catalog JSON/gzip snapshots and legacy-format projection.

use std::io::Write as _;
use std::sync::{Arc, OnceLock};

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use flate2::Compression;
use flate2::write::GzEncoder;
use overtone_model::AudioFormat;

use crate::protocol::CatalogResponse;

/// The full catalog as of one revision, as JSON, and gzipped once someone asks.
/// Building it reads every track, so it is built once per revision and shared.
pub(super) struct CachedCatalog {
    pub(super) rev: u64,
    pub(super) epoch: String,
    pub(super) json: Bytes,
    pub(super) gzip: OnceLock<Bytes>,
    /// The same catalog for apps from before [`crate::protocol::CATALOG_FORMATS`], made when
    /// one asks.
    pub(super) legacy: OnceLock<Arc<CachedCatalog>>,
}

impl CachedCatalog {
    /// Shares the cached bytes: a response costs no copy of the catalog.
    pub(super) fn gzipped(&self) -> Bytes {
        self.gzip.get_or_init(|| gzip(&self.json)).clone()
    }

    /// The catalog with only the formats every version of the app can read.
    pub(super) fn legacy(&self) -> Result<Arc<Self>, serde_json::Error> {
        if let Some(legacy) = self.legacy.get() {
            return Ok(Arc::clone(legacy));
        }
        let mut catalog: CatalogResponse = serde_json::from_slice(&self.json)?;
        for track in &mut catalog.tracks {
            if let Some(format @ (AudioFormat::Opus | AudioFormat::Vorbis)) =
                &mut track.properties.format
            {
                *format = AudioFormat::Other;
            }
        }
        let legacy = Arc::new(Self {
            rev: self.rev,
            epoch: self.epoch.clone(),
            json: serde_json::to_vec(&catalog)?.into(),
            gzip: OnceLock::new(),
            legacy: OnceLock::new(),
        });
        Ok(Arc::clone(self.legacy.get_or_init(|| legacy)))
    }
}

pub(super) fn json_response(body: Bytes, gzip: bool) -> Response {
    let mut response = Response::new(Body::from(body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    if gzip {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    response
}

pub(super) fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|part| part.trim().starts_with("gzip")))
}

pub(super) fn gzip(bytes: &[u8]) -> Bytes {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    // Writing to a Vec cannot fail.
    let _ = encoder.write_all(bytes);
    encoder.finish().unwrap_or_default().into()
}
