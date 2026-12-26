//! Where the servers are whose address is in no setting.

use crate::sign_in::{GitHubAddresses, GitLabAddresses};

/// Roots of the interfaces of these servers, without a `/` at the end.
#[derive(Clone, Debug, PartialEq)]
pub struct Addresses {
    pub bitbucket: String,
    pub codeberg: String,
    pub azure: String,
    pub trello: String,
    /// For signing in with the browser. What a repository needs of GitHub and
    /// GitLab goes to the server in the settings, or to theirs.
    pub github: GitHubAddresses,
    pub gitlab: GitLabAddresses,
}

impl Default for Addresses {
    fn default() -> Self {
        Self {
            bitbucket: gud_integrations::bitbucket::API.into(),
            codeberg: gud_integrations::codeberg::API.into(),
            azure: gud_integrations::azure::API.into(),
            trello: gud_integrations::trello::API.into(),
            github: GitHubAddresses::default(),
            gitlab: GitLabAddresses::default(),
        }
    }
}

#[cfg(not(feature = "test-hosts"))]
pub(crate) fn addresses() -> Addresses {
    Addresses::default()
}

#[cfg(feature = "test-hosts")]
mod test_hosts {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::Addresses;

    fn set() -> MutexGuard<'static, Option<Addresses>> {
        static SET: Mutex<Option<Addresses>> = Mutex::new(None);
        SET.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn addresses() -> Addresses {
        set().clone().unwrap_or_default()
    }

    /// For tests, which have servers of their own. Counts for the whole process,
    /// from the next request on.
    pub fn set_addresses(addresses: Addresses) {
        *set() = Some(addresses);
    }
}

#[cfg(feature = "test-hosts")]
pub(crate) use test_hosts::addresses;
#[cfg(feature = "test-hosts")]
pub use test_hosts::set_addresses;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_those_of_the_real_servers() {
        let Addresses { bitbucket, codeberg, azure, trello, github, gitlab } = Addresses::default();
        let all = [bitbucket, codeberg, azure, trello, github.device_code, github.token, github.api];
        assert_eq!(
            all,
            [
                "https://api.bitbucket.org/2.0",
                "https://codeberg.org/api/v1",
                "https://dev.azure.com",
                "https://api.trello.com/1",
                "https://github.com/login/device/code",
                "https://github.com/login/oauth/access_token",
                "https://api.github.com",
            ]
        );
        assert_eq!(
            [gitlab.authorize, gitlab.token, gitlab.api],
            [
                "https://gitlab.com/oauth/authorize",
                "https://gitlab.com/oauth/token",
                "https://gitlab.com/api/v4"
            ]
        );
    }
}
