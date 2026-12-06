# Munarium Lens: AI-readable docs

> Munarium Lens is an optional self-hosted HTTP service that computes text
> embeddings and reranks passages for Munarium Server. It ships as a container
> image with verified models inside and makes no downloads when serving.

These pages are written for AI agents that call Lens from other code, deploy
its image, or change this repository. They describe `main` at `c16613e` and the
published image 1.5.2, as of 6 December 2026. Each page names the source files
its statements come from; when a page and a source disagree, the source wins.
Before editing this repository, read [AGENTS.md](../../AGENTS.md).

## Pages

- [Overview](overview.md): what Lens is, why it exists, architecture, data flow, invariants, limits and known gaps
- [Docker image](docker.md): image names and tags, a minimal compose file, ports, volumes, health checks and authentication
- [HTTP API](api.md): the five routes, request and response shapes, and refusal codes
- [Configuration](configuration.md): every `LENS_*` environment variable with its default and range
- [Integration](integration.md): how Lens works with Munarium Server and Munarium Matrix, and what client libraries exist
- [Development](development.md): exact commands for building, testing and checking, and a map of the source

## Authoritative references

- [Endpoint profile](../reference/endpoint-profile.md): the full wire behaviour
- [Local development guide](../guides/local-development.md): the maintained environment variable table and model details
- [Serving and diagnosis](../operations/serving.md): service authentication and startup diagnosis
- [Release guide](../guides/release.md): release process and image signature verification
- [Decision register](../design/decisions.md): accepted, superseded and open decisions
- [History](../HISTORY.md): releases and significant changes
- [Documentation index](../README.md): every document, by section

## Status to keep in mind

- Production qualification is pending. Default limits are placeholders for local checks, not measured capacity.
- The published versions are 1.5.2 and 1.5.1, on Docker Hub only. The crate is not published.
- Lens 1.5.2 embeddings have 768 dimensions, and the Docker Hub README states that they need Munarium Server 1.5.2 or later. Server 1.5.2 was not released when these pages were written; see [Integration](integration.md).
