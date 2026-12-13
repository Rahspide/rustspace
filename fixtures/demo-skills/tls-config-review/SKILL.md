---
name: tls-config-review
description: Review TLS settings for protocol versions, ciphers, renewal and verification.
---

# tls-config-review

Use when a service terminates TLS, calls a TLS endpoint, or a scan flags its
configuration.

## Server side

1. Enable only current protocol versions; disable everything deprecated at the
   endpoint, not at a proxy that may be bypassed.
2. Restrict cipher suites to ones with forward secrecy; order matters only for
   compatibility, not security.
3. Present the full chain including intermediates. A chain that works in a
   browser because the client caches an intermediate still fails in scripts.
4. Enable session resumption and OCSP stapling only if the terminator supports
   them reliably; a broken stapler is worse than none.
5. Redirect plaintext to TLS on the same host, and set HSTS only after the
   redirect is proven for every subdomain in scope.
6. Keep key material readable only by the terminating process, and keep the
   private key out of images and repositories.

## Client side

1. Verify certificates and hostnames. Do not disable verification to make a test
   pass; add the test CA to the trust store instead.
2. Pin a CA, not a leaf certificate, unless the client and server ship together.
3. Set an explicit minimum version and a handshake timeout.

## Renewal

1. Automate issuance and reload. The reload step is the usual failure: a renewed
   certificate on disk with a process still serving the old one.
2. Alert on days-to-expiry, not on the expiry date.
3. Test the renewal path by issuing a replacement in staging and confirming the
   service serves it without a manual restart.

## Output

Report endpoint, protocol versions, cipher policy, chain status, renewal owner
and the verification command used.
