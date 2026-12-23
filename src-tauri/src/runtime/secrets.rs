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

/// Stores a secret under its raw account name (e.g. `gmail-imap-password`).
/// This is the generic form MCP `keychain:` references resolve through;
/// provider API keys go through the `provider:<id>`-namespaced wrappers.
pub fn set_secret(name: &str, value: &str) -> AppResult<()> {
    let value = value.trim();
    if value.is_empty() {
        return Err(AppError::msg("the secret is empty"));
    }
    entry(name)?
        .set_password(value)
        .map_err(|error| AppError::msg(format!("could not save the secret: {error}")))
}

/// Reads a secret by raw account name. `Ok(None)` means nothing stored yet.
pub fn get_secret(name: &str) -> AppResult<Option<String>> {
    match entry(name)?.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(AppError::msg(format!(
            "could not read the secret from the system keychain: {error}"
        ))),
    }
}

/// Removes a secret by raw account name. Missing entries are not an error.
pub fn delete_secret(name: &str) -> AppResult<()> {
    match entry(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(AppError::msg(format!(
            "could not delete the secret: {error}"
        ))),
    }
}

/// True when a generic secret is stored, without handing it back.
pub fn has_secret(name: &str) -> bool {
    matches!(get_secret(name), Ok(Some(_)))
}

/// Stores (or replaces) one provider's API key.
pub fn set_api_key(provider_id: &str, key: &str) -> AppResult<()> {
    set_secret(&account(provider_id), key)
}

/// Reads one provider's API key. `Ok(None)` means nothing was stored yet.
pub fn get_api_key(provider_id: &str) -> AppResult<Option<String>> {
    get_secret(&account(provider_id))
}

/// Removes one provider's API key. Missing entries are not an error.
pub fn delete_api_key(provider_id: &str) -> AppResult<()> {
    delete_secret(&account(provider_id))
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
