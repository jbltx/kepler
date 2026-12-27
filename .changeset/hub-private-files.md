---
default: patch
---

# Other users of the machine can't read the hub's files

The hub closes `.kepler/local` to other users, also in a project that has one already. Its log has the text of the documents and all messages. An edit keeps the rights of a document, so one that only you can read stays like that. `kepler hub token add` and `token remove` no longer wait forever if another program holds their lock. They give up after 5 seconds and say so.
