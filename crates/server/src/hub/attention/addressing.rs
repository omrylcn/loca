//! Caretaker addressing parsed from explicit message targets and mentions.
//! A name summons only while a caretaker wears it, or while it waits for its
//! first agent (`Hub::summons_caretaker`); a revoked caretaker's name summons
//! nobody, whoever wears it next.

use protocol::Message;

use super::super::Hub;

impl Hub {
    pub(in crate::hub) fn addressed_caretakers(&self, message: &Message) -> Vec<String> {
        let mut addressed = Vec::new();
        if let Some(target) = message.target.as_deref() {
            let target = target.to_lowercase();
            if self.summons_caretaker(&target) {
                addressed.push(target);
            }
        }
        // A reply addresses its author as a separate recipient, so a reply to a
        // caretaker summons them just like an explicit target/@mention. The
        // sort+dedup below collapses the duplicate when the same caretaker is
        // also targeted or mentioned, keeping exactly one summon.
        if let Some(author) = message.reply_to_sender.as_deref() {
            let author = author.to_lowercase();
            if self.summons_caretaker(&author) {
                addressed.push(author);
            }
        }
        addressed.extend(
            crate::hub::mentioned_names(&message.text)
                .into_iter()
                .filter(|name| self.summons_caretaker(name)),
        );
        addressed.sort();
        addressed.dedup();
        // A caretaker never summons itself. Its answer in a source loca
        // (`care_reply.rs`) may name it; summoning it again would let it
        // answer its own answer, one summons after another, without end.
        let sender = message.sender.to_lowercase();
        addressed.retain(|caretaker| *caretaker != sender);
        addressed
    }
}
