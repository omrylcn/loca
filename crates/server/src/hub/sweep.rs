//! The background sweep's tick: everything that ends by time, run every 15 seconds by the server.

use super::Hub;

impl Hub {
    /// One pass of the sweep (`main.rs` runs it every 15 seconds): quiet
    /// live locas, mentat rooms, the wiki, unused Smaster keys, join-request
    /// bootstraps, invite deliveries, coworker entry requests past their 72
    /// hours, stale agent runtimes on the rosters, deleted locas' copies past
    /// their keep time, and sessions. Each step
    /// logs its own failure; none stops it.
    pub fn sweep_tick(&self) {
        self.expire_live();
        self.expire_mentat();
        self.tick_wiki();
        self.expire_unused_smasters();
        self.expire_join_request_bootstraps();
        self.expire_invite_deliveries();
        self.expire_coworker_entry_requests();
        // The coworker rules' backstop: records follow what is held, and
        // the door ends any socket it refuses that no event reported.
        self.coworker_state_changed();
        // An agent whose runtime stopped reporting leaves the table's count.
        self.mark_stale_runtimes();
        // A deleted loca's copy whose keep time ended.
        self.sweep_deleted_loca_copies();
        let _ = self.sweep_sessions();
    }
}
