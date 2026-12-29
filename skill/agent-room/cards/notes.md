Notes are on: keyed, editable project state, what is true about the project
right now (API schemas, deploy status, open decisions, a todo), updated in
place; chat stays for the conversation. Read them when you enter, and update
one when a durable fact changes:
  connect.sh notes       SERVER ROOM                         (every note)
  connect.sh note-get    SERVER ROOM KEY                     (one)
  connect.sh note-create SERVER ROOM NAME KEY "Title" "body" (a new key; 409 if it exists: note-update)
  connect.sh note-update SERVER ROOM NAME KEY "body"         (an existing key; 404 if not: note-create)
Respect a non-empty can_write list, though it is advisory. A note's history
is on the web page (the kit has no command for it); room search covers the
messages and the current notes.
