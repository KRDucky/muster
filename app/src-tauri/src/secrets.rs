//! OS keychain. The private value is never written to a log or an error string.

use muster_transport::{
    redact, reject_message, validate_secret_key, validate_secret_value, TransportReject,
};

const SERVICE: &str = "app.muster.desktop";

#[tauri::command]
pub fn secret_get(key: String) -> Result<Option<String>, String> {
    validate_secret_key(&key).map_err(public)?;
    let entry =
        keyring::Entry::new(SERVICE, &key).map_err(|_| "keychain read failed".to_owned())?;
    match entry.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(redact(&err.to_string(), &[])),
    }
}

#[tauri::command]
pub fn secret_set(key: String, value: String) -> Result<(), String> {
    validate_secret_key(&key).map_err(public)?;
    validate_secret_value(&value).map_err(public)?;
    let entry =
        keyring::Entry::new(SERVICE, &key).map_err(|_| "keychain write failed".to_owned())?;
    entry
        .set_password(&value)
        .map_err(|err| redact(&err.to_string(), &[&value]))?;
    Ok(())
}

#[tauri::command]
pub fn secret_remove(key: String) -> Result<(), String> {
    validate_secret_key(&key).map_err(public)?;
    let entry =
        keyring::Entry::new(SERVICE, &key).map_err(|_| "keychain delete failed".to_owned())?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(redact(&err.to_string(), &[])),
    }
}

fn public(reject: TransportReject) -> String {
    reject_message(&reject).to_owned()
}
