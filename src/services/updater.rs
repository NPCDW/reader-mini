use cargo_packager_updater::{Config, UpdaterBuilder};
use std::time::Duration;

pub(crate) fn check_and_install() -> anyhow::Result<()> {
    let Some(endpoint) = option_env!("READER_MINI_UPDATE_ENDPOINT") else {
        return Ok(());
    };
    let Some(pubkey) = option_env!("READER_MINI_UPDATE_PUBKEY") else {
        return Ok(());
    };
    if endpoint.is_empty() || pubkey.trim().is_empty() {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_none() {
        return Ok(());
    }

    #[cfg(any(target_os = "linux", windows))]
    {
        let config = Config {
            endpoints: vec![endpoint.parse()?],
            pubkey: pubkey.to_owned(),
            ..Default::default()
        };
        let updater = UpdaterBuilder::new(env!("CARGO_PKG_VERSION").parse()?, config)
            .timeout(Duration::from_secs(30))
            .build()?;
        if let Some(update) = updater.check()? {
            update.download_and_install()?;
        }
    }

    Ok(())
}
