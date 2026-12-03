//! Running the account checks: at start for every account, and for one account where one is made.
//!
//! The checks themselves (what is missing, the notice, the once-key) live in
//! `store/account_checks.rs`. They run when the server starts, for every
//! live account, and wherever an account comes to exist (a rank or a Master
//! Agent admits someone, a join request is approved, a Smaster code is
//! minted for a name), for that one; never on a timer. A person told once is
//! never told again by the same check.

use super::super::Hub;

impl Hub {
    /// Run the account checks for `principal_id` (`Some`) or for every
    /// live account, and put each notice on its way to an open page. A
    /// failure is logged; it never stops what made the account.
    pub(in crate::hub) fn check_accounts(&self, principal_id: Option<&str>) {
        let told = match self.store.check_accounts(principal_id, self.now()) {
            Ok(told) => told,
            Err(error) => {
                tracing::warn!(%error, "account checks could not run");
                return;
            }
        };
        if principal_id.is_none() && !told.is_empty() {
            tracing::info!(
                told = told.len(),
                "account checks told people what their profile is missing"
            );
        }
        for notice in told {
            self.announce_notification(
                std::slice::from_ref(&notice.principal_id),
                &serde_json::json!({
                    "t": "notification",
                    "id": notice.id,
                    "title": notice.title,
                    "body": notice.body,
                    "from": "Loca",
                    "scope": "building",
                    "created_at": self.now(),
                }),
            );
        }
    }
}
