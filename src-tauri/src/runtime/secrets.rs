//! API keys and mail passwords in the operating system's credential store.
//!
//! Nothing here ever returns a secret to the frontend: the UI asks only
//! whether a key exists. The service name matches the app identifier, so the
//! entries show up under LocalAIse in the platform's credential manager.

use keyring::Entry;

use crate::error::{AppError, AppResult};

/// The credential service every LocalAIse secret is filed under.
const SERVICE: &str = "dev.LocalAIse.desktop";

fn entry(account: &str) -> AppResult<Entry> {
    Entry::new(SERVICE, account)
        .map_err(|error| AppError::msg(format!("cannot reach the system keychain: {error}")))
}

fn account(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

/// Stores (or replaces) one provider's API key.
pub fn set_api_key(provider_id: &str, key: &str) -> AppResult<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::msg("the API key is empty"));
    }
    entry(&account(provider_id))?
        .set_password(key)
        .map_err(|error| AppError::msg(format!("could not save the API key: {error}")))
}

/// Reads one provider's API key. `Ok(None)` means nothing was stored yet.
pub fn get_api_key(provider_id: &str) -> AppResult<Option<String>> {
    match entry(&account(provider_id))?.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::msg(format!(
            "could not read the API key from the system keychain: {error}"
        ))),
    }
}

/// Removes one provider's API key. Missing entries are not an error.
pub fn delete_api_key(provider_id: &str) -> AppResult<()> {
    match entry(&account(provider_id))?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::msg(format!(
            "could not delete the API key: {error}"
        ))),
    }
}

/// True when a key is stored, without handing the key itself around.
pub fn has_api_key(provider_id: &str) -> bool {
    matches!(get_api_key(provider_id), Ok(Some(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_are_namespaced_per_provider() {
        assert_eq!(account("openai"), "provider:openai");
        assert_ne!(account("openai"), account("openrouter"));
    }
}
