use aws_config::{
    default_provider::credentials::DefaultCredentialsChain,
    meta::region::ProvideRegion,
    profile::{ProfileFileCredentialsProvider, ProfileFileRegionProvider},
    Region,
};
use aws_credential_types::{
    provider::{ProvideCredentials, SharedCredentialsProvider},
    Credentials,
};
use object_store::{aws::AwsCredential, client::CredentialProvider};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::Mutex;

// Endpoint construction needs the region before the first request. This
// provider reads only shared local files. Remote credentials remain lazy.
pub(super) fn region(profile: Option<&str>) -> Option<String> {
    let mut builder = ProfileFileRegionProvider::builder();
    if let Some(name) = profile {
        builder = builder.profile_name(name);
    }
    futures_lite::future::block_on(builder.build().region()).map(|r| r.to_string())
}

pub(super) struct Provider {
    profile: Option<String>,
    region: String,
    state: Mutex<Option<(SharedCredentialsProvider, Credentials)>>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AWS credential provider")
    }
}

impl Provider {
    pub(super) fn new(profile: Option<String>, region: String) -> Self {
        Self {
            profile,
            region,
            state: Mutex::new(None),
        }
    }

    async fn source(&self) -> SharedCredentialsProvider {
        let region = Region::new(self.region.clone());
        match &self.profile {
            Some(name) => {
                let config = aws_config::provider_config::ProviderConfig::default()
                    .with_region(Some(region));
                SharedCredentialsProvider::new(
                    ProfileFileCredentialsProvider::builder()
                        .configure(&config)
                        .profile_name(name)
                        .build(),
                )
            }
            None => SharedCredentialsProvider::new(
                DefaultCredentialsChain::builder()
                    .region(region)
                    .build()
                    .await,
            ),
        }
    }
}

#[async_trait::async_trait]
impl CredentialProvider for Provider {
    type Credential = AwsCredential;
    async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
        let mut state = self.state.lock().await;
        if state.as_ref().is_none_or(|(_, c)| {
            c.expiry()
                .is_some_and(|t| t <= SystemTime::now() + Duration::from_secs(60))
        }) {
            let source = match state.as_ref() {
                Some((source, _)) => source.clone(),
                None => self.source().await,
            };
            // Process output and provider errors can contain credentials.
            let creds = source
                .provide_credentials()
                .await
                .ok()
                .filter(|c| c.expiry().is_none_or(|t| t > SystemTime::now()))
                .ok_or_else(|| object_store::Error::Unauthenticated {
                    path: "S3".into(),
                    source: "could not resolve AWS credentials".into(),
                })?;
            *state = Some((source, creds));
        }
        let (_, creds) = state.as_ref().unwrap();
        Ok(Arc::new(AwsCredential {
            key_id: creds.access_key_id().to_owned(),
            secret_key: creds.secret_access_key().to_owned(),
            token: creds.session_token().map(str::to_owned),
        }))
    }
}
