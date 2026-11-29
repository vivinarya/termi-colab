#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use anyhow::Result;
use colab_tui::config::{AppConfig, RuntimeSecrets, resolve_colab_binary};
use colab_tui::security::init_redacting_tracing;

fn main() -> Result<()> {
    init_redacting_tracing();
    let cfg = AppConfig::load_default()?;
    let _secrets = RuntimeSecrets::from_env();
    let colab_bin = resolve_colab_binary(cfg.colab_bin.as_deref());

    tracing::info!(
        accent = %cfg.theme_accent,
        gpu = ?cfg.default_gpu,
        colab_bin = %colab_bin.display(),
        "colab-tui Phase 0 baseline initialized"
    );
    Ok(())
}
