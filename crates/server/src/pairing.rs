//! Pairing a phone from the terminal, and managing paired phones.
//!
//! These run as separate short-lived processes beside the running server. They
//! share its library database, which holds the pairing session and the device
//! list, so the server needs no admin socket.

use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use overtone_companion::{PairingPayload, reachable_urls, start_pairing};
use overtone_core::model::DeviceId;
use overtone_library::Library;
use qrcode::render::unicode::Dense1x2;
use qrcode::{EcLevel, QrCode};

use crate::config::{DEFAULT_BIND, ServerError};

/// Library setting with the address the server last started on. `pair` runs as
/// its own process and has no other way to know it.
const BIND_SETTING: &str = "server_bind_address";

/// Records the address a starting server listens on, for [`begin_pairing`].
pub(crate) fn record_bind(library_path: &Path, bind: SocketAddr) -> Result<(), ServerError> {
    Ok(Library::open(library_path)?.set_setting(BIND_SETTING, &bind)?)
}

/// Opens the library of an existing server. A mistyped state folder is an
/// error, not a new empty library that would pair against the wrong identity.
fn open_existing(state_dir: &Path) -> Result<Library, ServerError> {
    let path = state_dir.join("library.sqlite");
    if !path.is_file() {
        return Err(ServerError::NoServerData(state_dir.to_path_buf()));
    }
    // Opening it would upgrade it here, without the copy the server keeps, and
    // possibly under a server that still runs the old version.
    if Library::schema_version_on_disk(&path)?
        .is_some_and(|found| found < overtone_library::SCHEMA_VERSION)
    {
        return Err(ServerError::NeedsUpgrade(state_dir.to_path_buf()));
    }
    Ok(Library::open(&path)?)
}

/// The addresses a phone should try, in order. Explicit `public_urls` win,
/// because only the operator knows the name a phone reaches the server by
/// (for example the `https://` address `tailscale serve` gives it). Without
/// them, the server's own address is used when it listens on a network
/// address. A server on loopback is not reachable from a phone, so there is
/// nothing sensible to guess.
pub fn phone_urls(bind: SocketAddr, public_urls: &[String]) -> Result<Vec<String>, ServerError> {
    if !public_urls.is_empty() {
        return public_urls
            .iter()
            .map(|url| {
                let url = url.trim().trim_end_matches('/');
                if url.starts_with("http://") || url.starts_with("https://") {
                    Ok(url.to_owned())
                } else {
                    Err(ServerError::BadPublicUrl(url.to_owned()))
                }
            })
            .collect();
    }
    match bind.ip() {
        ip if ip.is_unspecified() => Ok(reachable_urls(bind.port())),
        ip if ip.is_loopback() => Err(ServerError::NeedsPublicUrl(bind)),
        IpAddr::V4(ip) => Ok(vec![format!("http://{ip}:{}", bind.port())]),
        IpAddr::V6(ip) => Ok(vec![format!("http://[{ip}]:{}", bind.port())]),
    }
}

/// Starts a 5 minute pairing session on the server whose data is in
/// `state_dir`. `bind` is the address the server listens on, by default the one
/// it last started on, and `public_urls` override what phones are told to use.
pub fn begin_pairing(
    state_dir: &Path,
    host_name: &str,
    bind: Option<SocketAddr>,
    public_urls: &[String],
) -> Result<PairingPayload, ServerError> {
    let library = open_existing(state_dir)?;
    let bind = match bind {
        Some(bind) => bind,
        None => library.setting(BIND_SETTING)?.unwrap_or(DEFAULT_BIND),
    };
    let urls = phone_urls(bind, public_urls)?;
    let host_id = overtone_companion::ensure_host_id(&library)?;
    Ok(start_pairing(&library, &host_id, host_name, urls)?)
}

/// Draws `text` as a QR code with block characters. By default it is drawn
/// for a dark terminal (light blocks on the dark background are the light
/// modules); `light_terminal` flips it for dark text on a white background.
/// Includes the quiet zone a scanner needs.
pub fn render_qr(text: &str, light_terminal: bool) -> Result<String, ServerError> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .map_err(|err| ServerError::Qr(err.to_string()))?;
    let (dark, light) = if light_terminal {
        (Dense1x2::Dark, Dense1x2::Light)
    } else {
        (Dense1x2::Light, Dense1x2::Dark)
    };
    Ok(code
        .render::<Dense1x2>()
        .dark_color(dark)
        .light_color(light)
        .quiet_zone(true)
        .build())
}

/// A paired phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub device_id: DeviceId,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked: bool,
}

/// Every phone ever paired with the server, newest first, revoked ones too.
pub fn list_devices(state_dir: &Path) -> Result<Vec<DeviceRow>, ServerError> {
    let library = open_existing(state_dir)?;
    Ok(library
        .companion_server()
        .list_companion_devices()?
        .into_iter()
        .map(|device| DeviceRow {
            device_id: device.device_id,
            name: device.name,
            created_at: device.created_at,
            last_seen_at: device.last_seen_at,
            revoked: device.revoked_at.is_some(),
        })
        .collect())
}

/// Revokes the phone named by `selector`: its device ID, or its name when
/// exactly one active phone has that name. The phone's token stops working at
/// once, and it can pair again with a new code. Returns the revoked phone.
pub fn revoke_device(state_dir: &Path, selector: &str) -> Result<DeviceRow, ServerError> {
    let library = open_existing(state_dir)?;
    let active: Vec<_> = library
        .companion_server()
        .list_companion_devices()?
        .into_iter()
        .filter(|device| device.revoked_at.is_none())
        .collect();
    let by_id = active
        .iter()
        .find(|device| device.device_id.as_str() == selector);
    let by_name: Vec<_> = active
        .iter()
        .filter(|device| device.name.eq_ignore_ascii_case(selector))
        .collect();
    let chosen = match (by_id, by_name.as_slice()) {
        (Some(device), _) => device,
        (None, [device]) => device,
        (None, []) => return Err(ServerError::NoSuchDevice(selector.to_owned())),
        (None, several) => {
            return Err(ServerError::AmbiguousDevice {
                name: selector.to_owned(),
                ids: several.iter().map(|d| d.device_id.clone()).collect(),
            });
        }
    };
    library
        .companion_server()
        .revoke_companion_device(&chosen.device_id)?;
    Ok(DeviceRow {
        device_id: chosen.device_id.clone(),
        name: chosen.name.clone(),
        created_at: chosen.created_at,
        last_seen_at: chosen.last_seen_at,
        revoked: true,
    })
}
