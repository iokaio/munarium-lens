# Integration with the other Munarium products

Facts about Server and Matrix on this page come from their repositories as
read on 6 December 2026: [iokaio/munarium](https://github.com/iokaio/munarium)
at `8f85764` and [iokaio/munarium-matrix](https://github.com/iokaio/munarium-matrix)
at `db9eb6a`. Those repositories are authoritative for their own behaviour and
may have changed since.

## Munarium Server

Server is the only intended caller of Lens. Applications call Server; Server
calls Lens. Do not have an application call Lens directly to search governed
content, because Lens applies none of Server's authorization, tenancy,
provenance or citation rules.

Division of responsibility (source: [design plan](../design/design-plan.md#responsibilities)):

| Server | Lens |
|---|---|
| Collection enrollment, index identity and approval | Serves one embedding and one reranking model under exact names |
| Caller and collection authorization, tenant placement | Authenticates the calling service with a pool bearer |
| Budgets, attempt accounting, deadlines, retries | Enforces request limits and a bounded queue; reports token usage |
| Fusion, result and citation validation, release of evidence | Returns vectors and scores only |

How Server uses the two stages:

1. **Index build.** Server splits a collection into chunks and sends each passage to `POST /v1/embeddings`. It stores the vectors in its own semantic index, pinned to the embedding model name.
2. **Query.** Server embeds the query through Lens, searches its vectors alongside lexical search, and fuses the two lists.
3. **Rerank.** Server sends the query and the fused candidates to `POST /v1/rerank` and reorders them by score, keeping its own passages and citations.

Server configures Lens as a provider of kind `openai-compatible`, with the Lens
base URL, an optional `credentialRef` holding the same bearer as
`LENS_SERVICE_BEARER_FILE`, and the served model names. Inference is off by
default in Server (`MUNARIUM_INFERENCE=disabled`), and each collection is bound
and enrolled separately after a probe. The procedure and the provider schema
are in the Server guide
[Semantic indexing and reranking through an inference endpoint](https://github.com/iokaio/munarium/blob/8f857641a74a2b83b0316b169763f4e37ee12261/server/docs/guides/inference-endpoints.md).
Take field names from that guide, not from this page.

### Version compatibility

| Lens stage | Server version required | Status on 6 December 2026 |
|---|---|---|
| Reranking | 1.5.1 or later | Server 1.5.1 is published |
| Embedding (768 dimensions) | 1.5.2 or later | Server 1.5.2 is not released; the latest Server tag is `v1.5.1`, whose guide stores only 1,024-dimensional embeddings |

Source for the requirements: [DOCKERHUB.md](../../DOCKERHUB.md), "Server
compatibility". Work on Server 1.5.2 and on Lens's compatibility documentation
(branch `docs/server-1.5.2-compat`) was in progress on other branches when this
page was written. `DOCKERHUB.md` links to a Server guide at tag `v1.5.2`, which
did not exist yet. Check the Server repository's current release before
generating an embedding integration.

## Munarium Matrix

Lens and Matrix do not call each other. Matrix is the structured-evidence
service: it registers data sources, runs verified query contracts and seals
typed evidence into Server. Its README states that it never talks to a model
provider. Both products integrate only with Server.

## Client libraries

Lens has no client library and publishes no package: the crate sets
`publish = false` (`Cargo.toml`). Call it with any HTTP client using the
requests in [HTTP API](api.md). The only install step is pulling the image:

```sh
docker pull docker.io/iokaio/munarium-lens:1.5.2
```

Applications that want governed search use a Munarium Server client library.
Server's README lists version 1.5.1 of these packages; they talk to Server, not
to Lens.

| Language | Package | Install |
|---|---|---|
| Python | `munarium-client` on PyPI | `pip install munarium-client==1.5.1` |
| Rust | `munarium-client` on crates.io | `cargo add munarium-client@1.5.1` |
| .NET | `Ioka.Munarium.Client` on NuGet | `dotnet add package Ioka.Munarium.Client --version 1.5.1` |
| Java | `io.ioka.munarium:munarium-client` on Maven Central | Add the coordinate with version `1.5.1` |

The package names and version come from the Server README; the install commands
are the standard ones for each registry and were not run for this page. The
Server repository's `clients/README.md` is authoritative.

## Independent endpoints

Server accepts any endpoint that implements the same routes and passes its
probe. An agent asked to build a compatible endpoint should implement the
[endpoint profile](../reference/endpoint-profile.md) and compare against the
reference backend, whose algorithm in `src/reference.rs` is deterministic so
that exact vectors and scores can be reproduced.
