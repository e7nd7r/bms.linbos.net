//! Provider registry (DES-007 §Provider registry). Routes bearer tokens to a
//! provider by JWT `iss`, and password logins by `providerId`.

use std::collections::HashMap;
use std::sync::Arc;

use super::provider::IdentityProvider;

#[derive(Default)]
pub struct ProviderRegistry {
    by_id: HashMap<String, Arc<dyn IdentityProvider>>,
    by_issuer: HashMap<String, Arc<dyn IdentityProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a provider under its id and each of its issuers.
    pub fn register(&mut self, provider: Arc<dyn IdentityProvider>) {
        for issuer in provider.issuers() {
            self.by_issuer.insert(issuer, Arc::clone(&provider));
        }
        self.by_id.insert(provider.id().to_string(), provider);
    }

    pub fn by_id(&self, id: &str) -> Option<&Arc<dyn IdentityProvider>> {
        self.by_id.get(id)
    }

    pub fn by_issuer(&self, issuer: &str) -> Option<&Arc<dyn IdentityProvider>> {
        self.by_issuer.get(issuer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::provider::{AuthError, AuthenticatedSubject};
    use async_trait::async_trait;

    struct FakeProvider {
        id: &'static str,
        issuers: Vec<String>,
    }

    #[async_trait]
    impl IdentityProvider for FakeProvider {
        fn id(&self) -> &str {
            self.id
        }
        fn issuers(&self) -> Vec<String> {
            self.issuers.clone()
        }
        async fn verify_bearer(&self, _token: &str) -> Result<AuthenticatedSubject, AuthError> {
            Err(AuthError::NotSupported)
        }
    }

    #[test]
    fn routes_by_id_and_each_issuer() {
        let mut reg = ProviderRegistry::new();
        reg.register(Arc::new(FakeProvider {
            id: "local",
            issuers: vec!["bms-local".to_string()],
        }));
        reg.register(Arc::new(FakeProvider {
            id: "workos",
            issuers: vec![
                "https://a.example".to_string(),
                "https://b.example".to_string(),
            ],
        }));

        assert_eq!(reg.by_id("local").unwrap().id(), "local");
        assert_eq!(reg.by_issuer("bms-local").unwrap().id(), "local");
        // A provider with multiple issuers is reachable by each of them.
        assert_eq!(reg.by_issuer("https://a.example").unwrap().id(), "workos");
        assert_eq!(reg.by_issuer("https://b.example").unwrap().id(), "workos");
        // Unknown id / issuer ⇒ no route.
        assert!(reg.by_id("nope").is_none());
        assert!(reg.by_issuer("https://unknown").is_none());
    }
}
