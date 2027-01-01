//! One opaque OS credential per run configuration. Only IDs go in workspace JSON.
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) type Variables = BTreeMap<String, String>;

#[derive(Clone, Copy)]
pub(super) struct Credential(pub Uuid, pub Uuid);

impl Credential {
    fn account(self) -> String {
        format!("{}/{}", self.0, self.1)
    }

    pub fn read(self) -> Result<Variables> {
        let bytes = store::read(&self.account())
            .context("Cannot read private variables. Check your OS credential store.")?;
        serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("Invalid private environment credential"))
    }

    pub fn write(self, variables: &Variables) -> Result<()> {
        let bytes = serde_json::to_vec(variables)?;
        // CRED_MAX_CREDENTIAL_BLOB_SIZE is per generic credential, including JSON overhead.
        #[cfg(windows)]
        anyhow::ensure!(
            bytes.len() <= 2560,
            "Windows Credential Manager limits private variables to 2,560 bytes per configuration (including JSON encoding)."
        );
        store::write(&self.account(), &bytes)
            .context("Cannot save private variables in the OS credential store")
    }

    pub fn delete(self) -> Result<()> {
        store::delete(&self.account())
            .context("Cannot remove private variables from the OS credential store")
    }
}

#[cfg(all(not(test), any(target_os = "macos", target_os = "linux", windows)))]
mod store {
    use anyhow::Result;
    use keyring::Entry;
    pub fn read(account: &str) -> Result<Vec<u8>> {
        Ok(Entry::new("Pyde", account)?.get_secret()?)
    }
    pub fn write(account: &str, data: &[u8]) -> Result<()> {
        Ok(Entry::new("Pyde", account)?.set_secret(data)?)
    }
    pub fn delete(account: &str) -> Result<()> {
        Ok(Entry::new("Pyde", account)?.delete_credential()?)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod store {
    use anyhow::{Result, bail};
    pub fn read(_: &str) -> Result<Vec<u8>> {
        bail!("Unsupported credential store")
    }
    pub fn write(_: &str, _: &[u8]) -> Result<()> {
        bail!("Unsupported credential store")
    }
    pub fn delete(_: &str) -> Result<()> {
        bail!("Unsupported credential store")
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux", windows)))]
mod store {
    use anyhow::Result;
    use keyring::{Entry, mock::MockCredential};
    use std::{cell::RefCell, collections::HashMap, rc::Rc};
    thread_local! {static DATA: RefCell<HashMap<String,Rc<Entry>>> = RefCell::default();}
    fn entry(account: &str) -> Rc<Entry> {
        DATA.with_borrow_mut(|data| {
            data.entry(account.to_owned())
                .or_insert_with(|| {
                    Rc::new(Entry::new_with_credential(Box::<MockCredential>::default()))
                })
                .clone()
        })
    }
    pub fn read(account: &str) -> Result<Vec<u8>> {
        Ok(entry(account).get_secret()?)
    }
    pub fn write(account: &str, bytes: &[u8]) -> Result<()> {
        Ok(entry(account).set_secret(bytes)?)
    }
    pub fn delete(account: &str) -> Result<()> {
        Ok(entry(account).delete_credential()?)
    }
}
