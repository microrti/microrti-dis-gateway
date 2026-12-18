# Security policy

## Reporting a vulnerability

Report a vulnerability privately, through the "Report a vulnerability" button of the Security tab of this
repository (<https://github.com/microrti/microrti-dis-gateway/security/advisories/new>), not in a public
issue. A problem of the RTI or of the federate library goes to MicroRTI's own repository
(<https://github.com/microrti/microrti/security/advisories/new>).

The gateway reads DIS datagrams from the network: a datagram that makes it panic, loop, or use memory
without bound is a vulnerability. Say which version you used, how the datagram reaches the gateway
(multicast, broadcast or unicast, which port), and how to reproduce the problem, with the octets if you
have them. The report and the discussion stay private until a fixed release is out; the advisory then says
what was affected and which release fixes it.

## Supported versions

Fixes go into the next release of the latest minor version. While the major version is 0, older minor
versions are not maintained: move to the latest release to get a fix.
