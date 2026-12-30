pub(crate) use cargo_packager_updater::Update;
use cargo_packager_updater::{Config, UpdaterBuilder};
use std::time::Duration;

pub(crate) enum CheckResult {
    Unavailable,
    UpToDate,
    Available(Box<Update>),
}

pub(crate) fn check() -> anyhow::Result<CheckResult> {
    let Some(endpoint) = option_env!("READER_MINI_UPDATE_ENDPOINT") else {
        return Ok(CheckResult::Unavailable);
    };
    let Some(pubkey) = option_env!("READER_MINI_UPDATE_PUBKEY") else {
        return Ok(CheckResult::Unavailable);
    };
    if endpoint.is_empty() || pubkey.trim().is_empty() {
        return Ok(CheckResult::Unavailable);
    }

    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_none() {
        return Ok(CheckResult::Unavailable);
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
        Ok(match updater.check()? {
            Some(update) => CheckResult::Available(Box::new(update)),
            None => CheckResult::UpToDate,
        })
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    Ok(CheckResult::Unavailable)
}

pub(crate) fn install(update: &Update) -> anyhow::Result<()> {
    update.download_and_install()?;
    Ok(())
}
