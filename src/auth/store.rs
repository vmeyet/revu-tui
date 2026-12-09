use anyhow::{Result, ensure};

pub(crate) trait SecretStore {
    fn get(&self, account: &str) -> Result<Option<String>>;
    /// Whether a secret is kept for `account`, without asking to unlock the keychain.
    fn has(&self, account: &str) -> Result<bool>;
    fn set(&self, account: &str, secret: &str) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
}

/// An account holds only what a host (an IPv6 one in brackets too) or a provider name does: on either
/// backend's command line, nothing in it can end the account and start another option.
pub(super) fn plain(account: &str) -> Result<&str> {
    let is_plain =
        !account.is_empty() && account.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'));
    ensure!(is_plain, "not a keychain account name: {account:?}");
    Ok(account)
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryStore {
    items: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>> {
        Ok(self.items.lock().unwrap().get(account).cloned())
    }

    fn has(&self, account: &str) -> Result<bool> {
        Ok(self.items.lock().unwrap().contains_key(account))
    }

    fn set(&self, account: &str, secret: &str) -> Result<()> {
        self.items.lock().unwrap().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<()> {
        self.items.lock().unwrap().remove(account);
        Ok(())
    }
}

/// What every store does with one account: write, overwrite, read back, delete twice.
#[cfg(test)]
pub(super) fn assert_round_trip(store: &dyn SecretStore) {
    store.delete("probe").unwrap();
    assert_eq!(store.get("probe").unwrap(), None);
    assert!(!store.has("probe").unwrap());
    store.set("probe", r#"{"token":"one"}"#).unwrap();
    assert_eq!(store.get("probe").unwrap().as_deref(), Some(r#"{"token":"one"}"#));
    assert!(store.has("probe").unwrap());
    store.set("probe", "two").unwrap();
    assert_eq!(store.get("probe").unwrap().as_deref(), Some("two"));
    store.delete("probe").unwrap();
    store.delete("probe").unwrap();
    assert_eq!(store.get("probe").unwrap(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        assert_round_trip(&MemoryStore::default());
    }

    #[test]
    fn an_account_is_plain_when_it_holds_a_host_or_a_provider_name_only() {
        for account in ["gitlab.com", "gitlab.acme.dev:8443", "[fd00::1]:8443", "typesafe", "slack-cli_test"] {
            assert_eq!(plain(account).unwrap(), account);
        }
        for account in ["gitlab.com -s other", "gitlab.com\"", "gitlab.com'", "gitlab.com\nlist-keychains", ""] {
            assert!(plain(account).is_err(), "{account:?}");
        }
    }
}
