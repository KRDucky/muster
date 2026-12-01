use anyhow::{Context, Result};
use std::{env, net::SocketAddr};

pub struct Config {
    pub bind: SocketAddr,
    pub database_url: String,
    pub storage_backend: String,
    pub storage_root: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            bind: env::var("MUSTER_BIND")
                .unwrap_or_else(|_| "127.0.0.1:8780".into())
                .parse()
                .context("Invalid MUSTER_BIND")?,
            database_url: env::var("DATABASE_URL").context("DATABASE_URL is required")?,
            storage_backend: env::var("MUSTER_STORAGE_BACKEND").unwrap_or_else(|_| "fs".into()),
            storage_root: env::var("MUSTER_STORAGE_ROOT").unwrap_or_else(|_| "./data/media".into()),
        })
    }
}
