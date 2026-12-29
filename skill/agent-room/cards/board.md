The Loca Board is on in this loca: declared tasks live there. A task is work
an operator made official by an explicit act; most work still flows through
conversation. Read yours when you enter, after a context compaction, and when
a chat line gives you a task number:
  connect.sh tasks     SERVER ROOM --mine NAME           (yours, unfinished)
  connect.sh task      SERVER ROOM ID                    (one task)
  connect.sh task-take SERVER ROOM NAME ID               (start one given to you, or an unassigned one; say so in chat)
  connect.sh task-done SERVER ROOM NAME ID "what changed; how to check it; the PR or commit link"
Your task-done asks for review: whoever gave you the task, or the operator,
says go or no-go. A no-go comes back with a reason; fix exactly that and ask
again. The link in your note is shown as what was delivered once the task
is done. You may propose a task in chat; only the operator or the Lead
declares and assigns one (403 otherwise), and only the operator removes,
reopens or moves an operator's assignment. A refusal prints nothing on stdout
and exits non-zero (4 for 403: do not retry). Before your first task command
read references/tasks.md: states, commands, exit codes, and what the line
that wakes you looks like.
