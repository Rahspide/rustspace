---
name: container-image-hardening
description: Reduce a container image's privileges, size and attack surface.
---

# container-image-hardening

Use before an image goes to a shared registry or a production host.

## Build

1. Multi-stage build. Compilers, package managers and source stay in the builder
   stage; the runtime stage carries only the artefact and its runtime deps.
2. Pin the base image by digest, not by a floating tag.
3. Install dependencies in one layer with cache cleanup in the same layer; a
   separate cleanup layer still ships the bytes.
4. Never copy the repository root into the image. Use an explicit allowlist.
5. No secrets, credentials, `.git` or test fixtures in the final stage.

## Runtime

1. Run as a non-root numeric user. State the uid so a volume mount can be
   permissioned before start.
2. Set a PID 1 that reaps children, or rely on the runtime's init.
3. Declare the exposed port explicitly and bind the service to all interfaces
   only inside the container network.
4. Add a health check that fails for a partial outage, not only for a dead
   process.
5. Set memory and process limits at the orchestrator; document them in the image
   notes.
6. Read-only root filesystem where possible; mount writable paths explicitly.
7. No package manager cache in the runtime stage, and no shell unless a start
   script needs one.

## Verify

- `docker history` shows no unexpected large layer.
- The image runs with a read-only root and a non-root user.
- A trivy-style scan reports no high findings with a fix available.
- The container starts with no environment variables set and fails with a clear
  message if configuration is missing.

## Output

Report image size before and after, the user and capability settings, scan
result summary, and anything left intentionally for compatibility.
