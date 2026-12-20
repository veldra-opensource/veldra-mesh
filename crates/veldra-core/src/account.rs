//! Account management once logged in: username and password
//! change, deletion, and resuming a remembered session.
//!
//! The identity (the key pair) never changes: only its encrypted
//! wrapper is rebuilt, because the username is part of the authenticated data.

use std::fs;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::identity::{fingerprint_of, Identity};
use crate::profile::{
    associated_data, check_password, ProfileError, ProfileFile, ProfileStore, ProfileSummary,
    Session, FORMAT_VERSION,
};
use crate::pseudo;
use crate::registry::PseudoRegistry;
use crate::vault::{self, VaultError};

impl ProfileStore {
    /// Changes the username of account `public_key`, if it is free.
    pub fn rename(
        &self,
        public_key: &str,
        new_pseudo: &str,
        password: &str,
        registry: &dyn PseudoRegistry,
    ) -> Result<Session, ProfileError> {
        let new_pseudo = new_pseudo.trim();
        let mut file = self.find(public_key)?;
        if new_pseudo == file.pseudo {
            return Err(ProfileError::SamePseudo);
        }
        self.check_pseudo_for(new_pseudo, Some(public_key), registry)?;
        let secret = unlock(&file, password)?;
        let identity = Identity::from_secret(&secret);
        registry.reserve(&pseudo::normalize(new_pseudo), &identity)?;
        file.pseudo = new_pseudo.to_owned();
        self.reseal(&mut file, &secret, password)?;
        Ok(Session {
            pseudo: file.pseudo,
            identity,
        })
    }

    pub fn change_password(
        &self,
        public_key: &str,
        current: &str,
        new_password: &str,
    ) -> Result<(), ProfileError> {
        check_password(new_password)?;
        let mut file = self.find(public_key)?;
        let secret = unlock(&file, current)?;
        self.reseal(&mut file, &secret, new_password)
    }

    /// Deletes the account from this PC. Irreversible: the private key disappears.
    pub fn delete(&self, public_key: &str, password: &str) -> Result<(), ProfileError> {
        let file = self.find(public_key)?;
        unlock(&file, password)?;
        fs::remove_file(self.path_of(public_key))?;
        Ok(())
    }

    /// Reopens a session from the key kept by the system
    /// keychain ("Remember me").
    pub fn resume(&self, public_key: &str, secret: &[u8; 32]) -> Result<Session, ProfileError> {
        let file = self.find(public_key)?;
        let identity = Identity::from_secret(secret);
        if identity.public_key_hex() != file.public_key {
            return Err(ProfileError::BadCredentials);
        }
        Ok(Session {
            pseudo: file.pseudo,
            identity,
        })
    }

    /// Account file for a backup: the private key stays encrypted
    /// by the account password, asked for here to confirm.
    pub fn export(
        &self,
        public_key: &str,
        password: &str,
    ) -> Result<ExportedProfile, ProfileError> {
        let file = self.find(public_key)?;
        unlock(&file, password)?;
        Ok(ExportedProfile(file))
    }

    /// The account as it is stored (private key still encrypted by the
    /// account password), for the automatic backup of a logged-in user.
    pub fn export_stored(&self, public_key: &str) -> Result<ExportedProfile, ProfileError> {
        Ok(ExportedProfile(self.find(public_key)?))
    }

    /// Puts a backed-up account back on this PC. The same account (same key) is
    /// replaced; another account carrying the same username blocks it.
    pub fn import(&self, profile: &ExportedProfile) -> Result<ProfileSummary, ProfileError> {
        let file = &profile.0;
        let key = hex::decode(&file.public_key)
            .ok()
            .and_then(|v| <[u8; 32]>::try_from(v).ok())
            .ok_or(ProfileError::Corrupted)?;
        if file.version > FORMAT_VERSION || pseudo::validate(&file.pseudo).is_err() {
            return Err(ProfileError::Corrupted);
        }
        let wanted = pseudo::normalize(&file.pseudo);
        let clash = self
            .read_all()?
            .iter()
            .any(|p| p.public_key != file.public_key && pseudo::normalize(&p.pseudo) == wanted);
        if clash {
            return Err(ProfileError::PseudoTaken);
        }
        self.write(file)?;
        Ok(ProfileSummary {
            pseudo: file.pseudo.clone(),
            fingerprint: fingerprint_of(&key),
            created_at: file.created_at,
        })
    }

    fn find(&self, public_key: &str) -> Result<ProfileFile, ProfileError> {
        self.read_all()?
            .into_iter()
            .find(|p| p.public_key == public_key)
            .ok_or(ProfileError::UnknownProfile)
    }

    fn reseal(
        &self,
        file: &mut ProfileFile,
        secret: &[u8; 32],
        password: &str,
    ) -> Result<(), ProfileError> {
        file.secret = vault::seal(
            secret,
            password,
            &associated_data(&file.pseudo, &file.public_key),
            self.kdf,
        )
        .map_err(|_| ProfileError::Corrupted)?;
        self.write(file)
    }

    fn path_of(&self, public_key: &str) -> std::path::PathBuf {
        self.dir.join(format!("{public_key}.json"))
    }
}

/// Account as it travels in a backup: private key always
/// encrypted by the account password.
#[derive(Debug, Serialize, Deserialize)]
pub struct ExportedProfile(ProfileFile);

impl ExportedProfile {
    pub fn pseudo(&self) -> &str {
        &self.0.pseudo
    }

    /// Account for a backup made from a key held elsewhere than in a
    /// profile file (the account of a server, see the server web page).
    pub fn from_identity(
        pseudo: &str,
        identity: &Identity,
        password: &str,
        created_at: u64,
        kdf: vault::KdfParams,
    ) -> Result<Self, ProfileError> {
        check_password(password)?;
        let public_key = identity.public_key_hex();
        let secret = Zeroizing::new(identity.secret_bytes());
        let sealed = vault::seal(
            &secret,
            password,
            &associated_data(pseudo, &public_key),
            kdf,
        )
        .map_err(|_| ProfileError::Corrupted)?;
        Ok(Self(ProfileFile {
            version: FORMAT_VERSION,
            pseudo: pseudo.to_owned(),
            public_key,
            created_at,
            secret: sealed,
        }))
    }

    /// Opens the key with the account password (restoring a backup
    /// on a server, which keeps the key itself).
    pub fn unlock(&self, password: &str) -> Result<Session, ProfileError> {
        if self.0.version > FORMAT_VERSION || pseudo::validate(&self.0.pseudo).is_err() {
            return Err(ProfileError::Corrupted);
        }
        let secret = unlock(&self.0, password)?;
        let identity = Identity::from_secret(&secret);
        if identity.public_key_hex() != self.0.public_key {
            return Err(ProfileError::Corrupted);
        }
        Ok(Session {
            pseudo: self.0.pseudo.clone(),
            identity,
        })
    }

    pub fn created_at(&self) -> u64 {
        self.0.created_at
    }
}

impl Session {
    /// Raw private key, to be entrusted only to the system keychain.
    pub fn secret(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.identity.secret_bytes())
    }
}

fn unlock(file: &ProfileFile, password: &str) -> Result<Zeroizing<[u8; 32]>, ProfileError> {
    vault::open(
        &file.secret,
        password,
        &associated_data(&file.pseudo, &file.public_key),
    )
    .map_err(|e| match e {
        VaultError::Decrypt => ProfileError::WrongPassword,
        _ => ProfileError::Corrupted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_account_backup_round_trip() {
        let identity = Identity::generate();
        let fast = vault::KdfParams {
            memory_kib: 64,
            iterations: 1,
            parallelism: 1,
        };
        let exported =
            ExportedProfile::from_identity("Alice", &identity, "un mot de passe long", 5, fast)
                .unwrap();
        assert!(matches!(
            exported.unlock("mauvais mot de passe"),
            Err(ProfileError::WrongPassword)
        ));
        let session = exported.unlock("un mot de passe long").unwrap();
        assert_eq!(session.pseudo, "Alice");
        assert_eq!(session.identity.public_key_hex(), identity.public_key_hex());
        assert!(ExportedProfile::from_identity("Alice", &identity, "court", 5, fast).is_err());
    }
}
