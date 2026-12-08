# Integration with the other Munarium products

Facts about Server and Matrix on this page come from their repositories as
read on 7 December 2026: [iokaio/munarium](https://github.com/iokaio/munarium)
at tag `v1.5.3` (`3518883`), and
[iokaio/munarium-matrix](https://github.com/iokaio/munarium-matrix) at tag
`matrix-clients-v1.5.3` (`a4ed512`). Those repositories are authoritative for
their own behaviour and may have changed since.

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
`LENS_SERVICE_BEARER_FILE`, and the served model names. From Lens 1.6.0 the
base URL is `https://` with a host name the Lens certificate lists, and Server
trusts the CA through `MUNARIUM_CA_BUNDLE_FILE`; a Lens that sets
`LENS_TLS=disabled` is reached over `http://` only when Server sets
`MUNARIUM_OUTBOUND_TLS=optional` (see the
[serving guide](../operations/serving.md#tls)). Inference is off by
default in Server (`MUNARIUM_INFERENCE=disabled`), and each collection is bound
and enrolled separately after a probe. The procedure is in the Server guides
[Semantic search with Munarium Lens](https://github.com/iokaio/munarium/blob/3518883efcede1edb07bdf4dbf94db9618cfad03/server/docs/guides/lens.md)
and
[inference endpoints](https://github.com/iokaio/munarium/blob/3518883efcede1edb07bdf4dbf94db9618cfad03/server/docs/guides/inference-endpoints.md).
Take field names from those guides and from the example in the root README,
not from this page.

### Version compatibility

Server 1.5.3 was published on 7 December 2026 as `iokaio/munarium:1.5.3`,
image index digest
`sha256:35a04f7f35f78ff7748fa13a04b6fe1821d56911f7fef92d307b15f592f97beb`.

| Lens | Server | Embeddings | Reranking |
|---|---|---|---|
| 1.5.2 or 1.5.3 | 1.5.1 | Not supported: Server 1.5.1 accepts only 1,024-dimensional semantic indexes | Supported |
| 1.5.2 or 1.5.3 | 1.5.2 or later | Supported at 768 dimensions | Supported |

Source: root `README.md`,
[Using Lens with Munarium Server](../../README.md#using-lens-with-munarium-server),
and [DOCKERHUB.md](../../DOCKERHUB.md), "Server compatibility".

### Binding rules for generated configuration

The README section above holds the complete Server `ProviderConfig` and
collection binding. Copy them from there. These rules come from the same
section:

- Use the model names that `/v1/models` advertises. The CPU image serves `gte-modernbert-base-int8` and `gte-reranker-modernbert-base-int8`. With a usable GPU, the CUDA image serves `gte-modernbert-base-f16` and `gte-reranker-modernbert-base-f16`; without one, its automatic mode serves the INT8 names.
- Set `inference.embedDimensions: 768` in the provider configuration.
- Omit `embedding.query_instruction`, `embedding.passage_instruction` and `rerank.instruction`. The gte models take plain text.
- For Server 1.5.1, configure reranking alone: omit `models.embed`, `inference.embedDimensions` and the binding's `embedding` field.
- Changing the embedding model or its precision requires a new semantic index.

To start both products for a local evaluation, see
[Running Lens beside Munarium Server](docker.md#running-lens-beside-munarium-server).

## Munarium Matrix

Lens and Matrix do not call each other. Matrix is the structured-evidence
service: it registers data sources, runs verified query contracts and seals
typed evidence into Server. Its
[README](https://github.com/iokaio/munarium-matrix/blob/a4ed51261e9fda6245c63afc926c819c59aefb8f/README.md)
states that it never talks to a model provider. Both products integrate only
with Server. Matrix 1.5.3 was published on 7 December 2026 as
`iokaio/munarium-matrix:1.5.3`, image index digest
`sha256:87f90cd6e427bc3fa136209ec796925295df48925a57d2cae09c27d7bdb93c2a`.

## Client libraries

Lens has no client library and publishes no package: the crate sets
`publish = false` (`Cargo.toml`). Call it with any HTTP client using the
requests in [HTTP API](api.md). The only install step is pulling the image:

```sh
docker pull docker.io/iokaio/munarium-lens:1.5.3
```

Applications that want governed search use a Munarium Server client library.
Version 1.5.3 of these packages targets Server 1.5.3; they talk to Server, not
to Lens.

| Language | Package | Install |
|---|---|---|
| Python | `munarium-client` on PyPI | `pip install munarium-client==1.5.3` |
| Rust | `munarium-client` on crates.io | `cargo add munarium-client@1.5.3` |
| .NET | `Ioka.Munarium.Client` on NuGet | `dotnet add package Ioka.Munarium.Client --version 1.5.3` |
| Java | `io.ioka.munarium:munarium-client` on Maven Central | Add the coordinate with version `1.5.3` |

The package names come from the Server repository's
[clients/README.md](https://github.com/iokaio/munarium/blob/3518883efcede1edb07bdf4dbf94db9618cfad03/clients/README.md),
which is authoritative and at that commit names 1.5.3 as prepared. PyPI,
crates.io, NuGet and Maven Central each listed version 1.5.3 on 7 December
2026. The install commands are the standard ones for each registry and were
not run for this page.

## Independent endpoints

Server accepts any endpoint that implements the same routes and passes its
probe. An agent asked to build a compatible endpoint should implement the
[endpoint profile](../reference/endpoint-profile.md) and compare against the
reference backend, whose algorithm in `src/reference.rs` is deterministic so
that exact vectors and scores can be reproduced.
