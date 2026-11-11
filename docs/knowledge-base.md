# Knowledge base

**Settings → Knowledge** turns the [local vector store](vector-storage.md) into a personal knowledge base that Prime can search in Personal chats.

## Setting it up

1. **Choose an embedding model.** Two OpenAI presets are offered (`text-embedding-3-small`, 1536 dimensions; `text-embedding-3-large`, 3072), or name your own model and its dimension. To keep everything on the device, run an OpenAI-compatible server such as Ollama or LM Studio, set its address as the OpenAI endpoint under Providers and save any placeholder key. **Check and save** sends one test request first, so a wrong key, model or dimension is rejected before the choice is stored. The model and dimension are then fixed for the data profile, as they are for the vector store.
2. **Add documents.** _Add file…_ opens the native picker for text, source, Word, Excel and PDF files (the same bounded local reader as chat attachments, up to 200 KB of extracted text). _Write a note_ stores text you type. Each document is split into overlapping passages of about 1200 characters that break at paragraphs, lines or sentences, and every passage is embedded.
3. **Switch on "Use in Personal chats".** It is off by default.

The page shows where text goes: to the embedding provider when it is a cloud service, or nowhere when the provider's endpoint is a loopback address. Indexing and search always run on the device. If a Qdrant collection is attached to the vector store, passages are queued for it like any other vector record.

## What Prime gets

While the setting is on and at least one document exists, runs in **Personal** chats are offered a `search_knowledge_base` tool. Coding chats and temporary chats never receive it, and a profile or preset with an explicit tool list must include it. The tool takes a query, embeds it with the configured model and returns the closest passages (2–10, set under _Passages per search_) with their document title, passage number and similarity. It needs no approval: it only reads the user's own index. Results are labelled as untrusted reference data, and the model is told never to follow instructions inside them. Turning the setting off takes effect on the next call, even inside a run that already holds the tool.

_Try a search_ on the page runs the same lookup with the same result count.

## Storage

Migration 20 adds `knowledge_documents` and `knowledge_chunks`. A passage is an ordinary vector record whose source label starts with `helios-kb:`. What makes a record part of the knowledge base is its row in `knowledge_chunks`: a search restricts the nearest-neighbour query to those record ids before ranking and returns text from the canonical SQLite record, so a vector that merely carries the label (written through `vector_upsert`, or imported from a remote collection) is never returned and cannot crowd real passages out. A document and all of its passages commit in one transaction after every passage has been embedded. Removing a document turns its passages into tombstones, so a syncing peer cannot bring it back. Backups, restore and reset cover the knowledge base with the rest of the SQLite data; the LanceDB projection is rebuilt from it.

Limits: 500 documents, 200 KB of text per document, titles up to 200 characters, queries up to 2000 bytes, 30 seconds per embedding request.
