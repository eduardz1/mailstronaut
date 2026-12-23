//! Puts the passwords of the made-up accounts into the keyring file which a sandboxed application
//! opens with the key from the desktop. `flatpak/in-sandbox.sh` asks for it.

use std::{collections::HashMap, path::PathBuf};

use oo7::file::UnlockedKeyring;

const PASSWORD: &str = "SYNTHETIC-DAILY-SECRET-NOT-REAL";

#[tokio::test]
#[ignore = "only for flatpak/in-sandbox.sh"]
async fn seed_portal_keyring() {
    let path = |name| PathBuf::from(std::env::var_os(name).expect("path"));
    let keyring = path("MAILSTRONAUT_SEED_KEYRING");
    let secret = std::fs::read(path("MAILSTRONAUT_SEED_SECRET")).expect("portal secret");
    std::fs::create_dir_all(keyring.parent().expect("folder")).expect("folder");
    let keyring = UnlockedKeyring::load(&keyring, Some(oo7::Secret::from(secret)))
        .await
        .expect("keyring");
    for account in ["work", "home"] {
        // The same attributes the application uses for a password.
        let attributes = HashMap::from([
            ("application", include_str!("../../../assets/app-id")),
            ("account", account),
            ("reference", account),
            ("purpose", "password"),
        ]);
        keyring
            .create_item("Synthetic", &attributes, oo7::Secret::text(PASSWORD), true)
            .await
            .expect("password");
    }
}
