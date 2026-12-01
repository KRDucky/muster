use anyhow::{Context, Result, bail};
use opendal::{Operator, services};
use std::env;

use crate::config::Config;

pub async fn initialize(config: &Config) -> Result<Operator> {
    let operator = match config.storage_backend.as_str() {
        "fs" => {
            tokio::fs::create_dir_all(&config.storage_root)
                .await
                .context("Failed to create media directory")?;

            let root = tokio::fs::canonicalize(&config.storage_root).await?;

            let root = root.to_str().context("Invalid media directory path")?;

            Operator::new(services::Fs::default().root(root))?
        }

        "s3" => {
            let bucket = env::var("MUSTER_S3_BUCKET").context("MUSTER_S3_BUCKET is required")?;

            let endpoint =
                env::var("MUSTER_S3_ENDPOINT").context("MUSTER_S3_ENDPOINT is required")?;

            let region = env::var("MUSTER_S3_REGION").unwrap_or_else(|_| "us-east-1".into());

            let access_key = env::var("MUSTER_S3_ACCESS_KEY_ID")
                .context("MUSTER_S3_ACCESS_KEY_ID is required")?;

            let secret_key = env::var("MUSTER_S3_SECRET_ACCESS_KEY")
                .context("MUSTER_S3_SECRET_ACCESS_KEY is required")?;

            Operator::new(
                services::S3::default()
                    .bucket(&bucket)
                    .endpoint(&endpoint)
                    .region(&region)
                    .access_key_id(&access_key)
                    .secret_access_key(&secret_key),
            )?
        }

        other => bail!("Unsupported storage backend: {other}"),
    };

    operator
        .check()
        .await
        .context("Storage availability check failed")?;

    tracing::info!(
        backend = %config.storage_backend,
        "Media storage initialized"
    );

    Ok(operator)
}
