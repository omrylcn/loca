//! The background sweep's tick: everything that ends by time, run every 15 seconds by the server.

use super::Hub;

impl Hub {
    /// One pass of the sweep (`main.rs` runs it every 15 seconds): quiet
    /// live locas, mentat rooms, the wiki, unused Smaster keys, join-request
    /// bootstraps, invite deliveries, coworker entry requests past their 72
    /// hours, Outbox messages past their 24 and those the model has yet to
    /// check, the weekly notice of agents with no coworker, stale agent
    /// runtimes on the rosters, deleted locas' copies past their keep time,
    /// polls past their closing time, routines come due, the nightly backup (begun here, taken
    /// on a thread of its own), and sessions. Each step logs its own
    /// failure; none stops it.
    pub fn sweep_tick(&self) {
        self.expire_live();
        self.expire_mentat();
        self.tick_wiki();
        self.expire_unused_smasters();
        self.expire_join_request_bootstraps();
        self.expire_invite_deliveries();
        self.expire_coworker_entry_requests();
        // Held messages that waited 24 hours for their approver.
        self.expire_outbox();
        // Held messages the Outbox model has yet to check (a restart lost the queue).
        self.outbox_judge_sweep();
        // The Master's weekly word while an agent has had no coworker for a week.
        self.weekly_unclaimed_notice();
        // The coworker rules' backstop: records follow what is held, and
        // the door ends any socket it refuses that no event reported.
        self.coworker_state_changed();
        // An agent whose runtime stopped reporting leaves the table's count.
        self.mark_stale_runtimes();
        // A deleted loca's copy whose keep time ended.
        self.sweep_deleted_loca_copies();
        // Meeting transcripts thirty days after their meeting started.
        self.expire_meeting_text();
        // Polls whose closing time passed: closed, with their result line.
        self.expire_polls();
        // Routines: the period come due, its reminder, an owner who left.
        self.sweep_routines();
        // The night's backup when its time has come, and what a start left of one.
        self.sweep_backups();
        let _ = self.sweep_sessions();
    }

    /// At start-up, before anyone is served: what a stop left in the folders
    /// the server keeps zips in.
    pub(super) fn repair_kept_zips(&self) {
        self.repair_deleted_loca_copies();
        self.repair_backups();
    }
}
