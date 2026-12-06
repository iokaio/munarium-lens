# Lens documentation

Munarium Lens is the optional self-hosted embedding and reranking endpoint for
Munarium Server. This index lists every document by section. AI agents should
start at the [AI-readable docs](ai/README.md).

## Start here

| Reader | Read in this order |
|---|---|
| Evaluator | [Repository README](../README.md), [Docker Hub README](../DOCKERHUB.md), [model runtime and model pair](design/model-runtime.md), [reranker evaluation](design/reranker-eval.md) |
| Operator | [Serving and diagnosis](operations/serving.md), [environment variables](guides/local-development.md#reference-backend), [scaling and rollback](operations/scaling.md), [verifying an image](guides/release.md#verify-an-image) |
| Developer or integrator | [Endpoint profile](reference/endpoint-profile.md), [local development](guides/local-development.md), [design plan](design/design-plan.md), [Contributing](../CONTRIBUTING.md) |
| Security reviewer | [Security policy](../SECURITY.md), [service authentication](operations/serving.md#service-authentication), [artifacts and offline serving](design/artifacts-and-serving.md), [replica membership and admission](design/replication.md), [third-party notices](../THIRD_PARTY_NOTICES.md) |
| Release reviewer | [Changelog](../CHANGELOG.md), [release guide](guides/release.md), [qualification and release receipts](design/qualification.md), [decision register](design/decisions.md), [history](HISTORY.md) |

## Getting started

The quick start lives outside `docs/`, in the files that GitHub and Docker Hub display.

- [Repository README](../README.md): what Lens is, a one-command local container, and model facts
- [Docker Hub README](../DOCKERHUB.md): image variants, service configuration, signature verification and Server compatibility

## Guides

Task instructions for contributors and release maintainers. [Section index](guides/README.md)

- [Run Lens locally](guides/local-development.md): build, test, probe the reference and gte backends, set environment variables, and build images from source
- [Releasing Lens](guides/release.md): rehearse and publish a Docker Hub release, and verify image signatures and attestations

## Reference

Facts to look up while integrating. [Section index](reference/README.md)

- [Endpoint profile](reference/endpoint-profile.md): routes, request and response shapes, limits and the ordered refusal codes
- [Environment variables and defaults](guides/local-development.md#reference-backend): the configuration table in the local guide
- [Pinned model manifests](design/gte-manifests): the four JSON manifests compiled into the binary

## Operations

Runbooks for running Lens as a service. [Section index](operations/README.md)

- [Serving and diagnosis](operations/serving.md): service bearer, model-backed startup, readiness checks and failure diagnosis
- [Scale, drain and roll back](operations/scaling.md): the procedure to qualify for adding, draining and restoring workers

## Security

- [Security policy](../SECURITY.md): private vulnerability reporting and the security boundary
- [Service authentication](operations/serving.md#service-authentication): the pool bearer, TLS placement and rotation
- [Artifacts and offline serving](design/artifacts-and-serving.md): manifest verification before any model loads

## Release

- [Changelog](../CHANGELOG.md): changes by version
- [Releasing Lens](guides/release.md): the release workflow and image verification
- [Qualification and release receipts](design/qualification.md): the evidence a production release requires

## Design and decisions

Why Lens is built as it is; these pages also serve as the concept documentation. [Section index](design/README.md)

- [Design and implementation plan](design/design-plan.md): responsibilities, milestones LENS-0 to LENS-3, work packages and open decisions
- [Decision register](design/decisions.md): each accepted, superseded and open decision with its owner
- [Model runtime and model pair](design/model-runtime.md): the gte models, ONNX Runtime, served names and manifest digests
- [Artifacts and offline serving](design/artifacts-and-serving.md): manifest contents, model identity and startup verification
- [Replica membership and admission](design/replication.md): worker states, queue bounds and tenant placement
- [Qualification and release receipts](design/qualification.md): receipt definitions and the workspace exercise
- [Reranker evaluation](design/reranker-eval.md): the historical CPU pilot behind the model decisions

## History

- [History](HISTORY.md): the current state of the code and docs, and each significant effort and release
- [Reorganisation map](reorg-map.md): old and new paths from the December 2026 reorganisation, and files kept in place

## AI-readable docs

- [AI docs index](ai/README.md): concise, source-cited pages for agents that build against or modify Lens
