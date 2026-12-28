//! Linux integration over the same D-Bus client as MPRIS.
use std::path::Path;
use std::time::Duration;

async fn session() -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()
        .method_timeout(Duration::from_secs(5))
        .build()
        .await
}

/// The session connection owns the inhibition. Closing it also releases
/// the cookie if the screen saver disappears before the explicit release.
pub(crate) struct Inhibitor {
    proxy: zbus::Proxy<'static>,
    cookie: u32,
}

impl Inhibitor {
    pub(crate) fn new() -> zbus::Result<Self> {
        zbus::block_on(async {
            let bus = session().await?;
            let proxy = zbus::Proxy::new(
                &bus,
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
            )
            .await?;
            let cookie = proxy
                .call("Inhibit", &("Overtone", "Playing the Visualizer"))
                .await?;
            Ok(Self { proxy, cookie })
        })
    }
}

impl Drop for Inhibitor {
    fn drop(&mut self) {
        let _ = zbus::block_on(self.proxy.call_method("UnInhibit", &(self.cookie,)));
    }
}

pub(crate) fn reveal(path: &Path) -> std::io::Result<()> {
    let url = tauri::Url::from_file_path(path)
        .map_err(|()| std::io::Error::other("expected an absolute file path"))?;
    let result = zbus::block_on(async {
        let bus = session().await?;
        let proxy = zbus::Proxy::new(
            &bus,
            "org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1",
        )
        .await?;
        proxy
            .call_method("ShowItems", &(vec![url.as_str()], ""))
            .await
    });
    match result {
        Ok(_) => Ok(()),
        Err(error) => {
            open::that_detached(path.parent().ok_or_else(|| std::io::Error::other(error))?)
        }
    }
}
