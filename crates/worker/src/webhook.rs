//! An outside service an action calls, such as a deploy or a preview's promotion, through the
//! `webhook` connector. It's only ever called by the outbox, once the action's approvals are in, with the run's
//! idempotency key.
//!
//! Before its connector starts, the address in its login is checked here with `sepia_gateway::hosts`: https, never a
//! cloud's metadata service, and never this machine or a private network unless the operator allows local services with
//! `SEPIA_ALLOW_LOCAL_SERVICES=1`. The connector checks the same again as it sends, sends only to the address it
//! checked then, and follows no redirect, so the token only ever reaches that one host. Nothing here says the login.

use sepia_gateway::hosts;

/// The connector that calls an outside service.
pub const CONNECTOR: &str = "webhook";

/// A system's login, where the connector will find it: its variable, which wins, or the login sealed in Connect.
fn login_of(system: &str) -> Option<String> {
    if let Some(given) = std::env::var(crate::source::dsn_env(system)).ok().filter(|v| !v.trim().is_empty()) {
        return Some(given);
    }
    match crate::logins::open(system) {
        crate::logins::Opened::Login(login) => Some(login),
        _ => None,
    }
}

/// Why a webhook's connector mustn't start with the login it would be given, if it mustn't. Another connector, or one
/// with no login yet, is for the connector to answer.
pub fn refused(system: &str, connector: &str) -> Option<String> {
    if connector != CONNECTOR {
        return None;
    }
    refused_address(&login_of(system)?)
}

/// The same, for a login.
pub fn refused_address(login: &str) -> Option<String> {
    let base = login.trim().split(['?', '#']).next().unwrap_or_default();
    let Some(address) = hosts::parse(base) else {
        return Some("the service's login has to be its https address with the token after ?, such as https://HOST/PATH?auth=bearer&token=..., and no name or password in the address".to_string());
    };
    hosts::outside_refused(&address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_that_could_reach_inside_the_firm_is_refused() {
        assert!(refused_address("https://user:pw@hooks.example.com?token=x").is_some());
        assert!(refused_address("ftp://hooks.example.com?token=x").is_some());
        assert!(refused_address("https://169.254.169.254/latest?token=x").unwrap().contains("metadata"));
        assert!(refused_address("http://93.184.216.34/hook?token=x").unwrap().contains("https"));
        assert_eq!(refused_address("https://93.184.216.34/hook?auth=bearer&token=x"), None);
        assert_eq!(refused("anything", "stripe"), None, "another connector is for itself");
    }
}
