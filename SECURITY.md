# Security Policy

## Overview

Muster is an open-source, self-hostable gaming and community platform. The security, privacy, and integrity of our users, community administrators, and infrastructure are fundamental to the project.

We welcome responsible security research and encourage researchers, developers, and community members to report potential vulnerabilities.

## Supported Versions

Muster is currently under active development. Until the project reaches a stable release, security fixes will primarily target the latest development and release versions.

| Version | Security Support |
| --- | --- |
| `main` branch | :white_check_mark: |
| Latest official release | :white_check_mark: |
| Latest official pre-release | :white_check_mark: |
| Superseded releases | :x: |
| Experimental branches | :x: |
| Unofficial builds and forks | :x: |

Security fixes may be backported to previous releases at the maintainers' discretion.

A formal version support lifecycle and long-term support (LTS) policy may be introduced following the first stable release.

## Reporting a Vulnerability

**Do not report security vulnerabilities through public GitHub issues, discussions, pull requests, or public community channels.**

Please report vulnerabilities privately through GitHub's vulnerability reporting system:

**[Report a Security Vulnerability](https://github.com/KRDucky/muster/security/advisories/new)**

When submitting a vulnerability report, please include as much of the following information as possible:

- A description of the vulnerability.
- The affected component, version, branch, or commit.
- Steps necessary to reproduce the vulnerability.
- Any prerequisites or configuration requirements.
- Proof-of-concept code, if available.
- The potential security impact.
- Relevant logs, screenshots, or diagnostic information.
- Suggested mitigation or remediation, if known.

Please remove passwords, authentication tokens, private keys, personal information, and other sensitive data from submitted reports.

## Scope

This security policy applies to officially maintained Muster components, including:

- Muster server and backend services.
- Muster desktop client.
- Web-based administration interfaces.
- REST APIs, WebSocket connections, and real-time communication services.
- Authentication, authorization, and session management.
- Third-party identity provider integrations.
- Community discovery and server indexing services.
- User roles, permissions, and access control.
- Direct messaging and community communications.
- Voice, video, streaming, and screen-sharing functionality.
- Media uploads, attachments, and document handling.
- Database access, migrations, and storage mechanisms.
- Official deployment configurations and container images.
- Software update and distribution mechanisms.
- Official CI/CD pipelines and software supply chains.
- Official integrations, extensions, and plugins.

This policy covers these components as they are introduced into the project.

## Vulnerabilities of Interest

We are particularly interested in vulnerabilities involving:

- Remote code execution (RCE).
- Authentication or authorization bypass.
- Privilege escalation.
- Account takeover.
- Cross-community or cross-tenant data exposure.
- Unauthorized access to private messages or restricted channels.
- SQL injection and other injection vulnerabilities.
- Cross-site scripting (XSS).
- Cross-site request forgery (CSRF).
- Server-side request forgery (SSRF).
- Insecure direct object references (IDOR).
- Path traversal and arbitrary file access.
- Unsafe file uploads.
- Credential, token, or sensitive information disclosure.
- Cryptographic implementation weaknesses.
- Insecure inter-process communication.
- Desktop client sandbox or capability boundary violations.
- Peer-to-peer communication security weaknesses.
- Unauthorized access to voice, video, or screen-sharing sessions.
- Software update tampering.
- Dependency and software supply-chain vulnerabilities.
- Remotely exploitable denial-of-service vulnerabilities.
- Violations of user privacy or established security boundaries.

This list is not exhaustive. Any vulnerability that compromises the confidentiality, integrity, availability, or privacy of Muster users or infrastructure is of interest.

## Out of Scope

The following are generally considered outside the scope of this policy unless a demonstrable vulnerability in Muster contributes to the issue:

- Social engineering, phishing, or physical attacks.
- Vulnerabilities in unrelated third-party services.
- Issues caused solely by unsupported or modified builds.
- Vulnerabilities resulting solely from insecure administrator configurations contrary to documented requirements.
- Compromised credentials unrelated to a Muster vulnerability.
- Automated scanner findings without a demonstrable security impact.
- Feature requests or general software defects without security implications.
- Attacks requiring an already fully compromised host operating system.
- Volumetric denial-of-service attacks against public infrastructure.
- Spam, harassment, or other community moderation issues unrelated to a technical security vulnerability.

Vulnerabilities in third-party dependencies may still be reported if they directly affect Muster or its officially distributed software.

## Vulnerability Response Process

The Muster maintainers will make reasonable efforts to:

1. Acknowledge receipt of the vulnerability report.
2. Investigate and reproduce the reported issue.
3. Assess its severity and potential impact.
4. Coordinate with the reporting researcher when additional information is required.
5. Develop and validate an appropriate fix or mitigation.
6. Coordinate the release of security updates.
7. Publish a security advisory when appropriate.
8. Credit the reporting researcher, provided they consent to public attribution.

### Response Targets

| Action | Target |
| --- | --- |
| Initial acknowledgment | Within 7 calendar days |
| Preliminary assessment | Within 14 calendar days |
| Critical vulnerability remediation | As soon as reasonably possible |
| Progress updates | Approximately every 14 days while actively investigating |
| Public disclosure | Coordinated with the availability of a fix or mitigation |

These are best-effort targets, not contractual guarantees. Muster is an open-source project, and response times may vary depending on maintainer availability, vulnerability complexity, and severity.

## Vulnerability Severity

Vulnerabilities may be assessed using the Common Vulnerability Scoring System (CVSS), supplemented by practical considerations such as exploitability, deployment configuration, affected users, and potential impact.

| Severity | CVSS Score | Priority |
| --- | --- | --- |
| Critical | 9.0–10.0 | Immediate attention |
| High | 7.0–8.9 | Expedited remediation |
| Medium | 4.0–6.9 | Prioritized remediation |
| Low | 0.1–3.9 | Scheduled remediation |
| Informational | 0.0 | Reviewed as appropriate |

The maintainers reserve the right to adjust remediation priorities based on the actual risk to Muster deployments and users.

## Coordinated Vulnerability Disclosure

We support coordinated vulnerability disclosure and request that researchers:

- Report vulnerabilities privately.
- Provide maintainers a reasonable opportunity to investigate and resolve reported issues.
- Avoid publicly releasing exploit code or technical details before coordinated disclosure.
- Avoid accessing, modifying, or destroying data belonging to other users.
- Avoid disrupting production services or community infrastructure.
- Stop testing immediately if sensitive information belonging to another user is encountered.
- Cooperate with maintainers during investigation and remediation.

We aim to resolve and coordinate disclosure of confirmed vulnerabilities within 90 days where reasonably possible. Complex issues may require additional time, which should be communicated to the reporting researcher.

This policy is not intended to prevent legitimate security research or indefinite disclosure of unresolved vulnerabilities.

## Good-Faith Security Research and Safe Harbor

Muster welcomes good-faith security research conducted in accordance with this policy.

To the extent within our authority, the Muster maintainers consider research performed in accordance with this policy to be authorized and will not initiate legal action solely on the basis of such research.

Researchers should:

- Conduct testing against systems they own or have explicit permission to test.
- Make reasonable efforts to avoid privacy violations, data loss, and service disruptions.
- Limit testing to what is necessary to demonstrate a vulnerability.
- Avoid establishing persistence or maintaining unauthorized access.
- Avoid collecting or retaining unnecessary sensitive information.
- Comply with applicable laws and regulations.

This safe harbor applies only to systems and resources over which the Muster project has the authority to grant permission.

It does not authorize testing against independently operated Muster servers, third-party services, or infrastructure without the explicit permission of their respective owners.

## Self-Hosted Deployments

Muster is designed to support independently operated community servers. Administrators are responsible for securing and maintaining their own deployments.

We strongly recommend that administrators:

- Keep Muster and its dependencies up to date.
- Use supported release versions.
- Configure HTTPS/TLS for external communications.
- Use strong, unique credentials.
- Restrict administrative access.
- Apply the principle of least privilege.
- Protect database credentials, API keys, and authentication secrets.
- Avoid unnecessarily exposing internal services to the public internet.
- Maintain regular, tested backups.
- Monitor security advisories and relevant system logs.
- Review community roles and permissions regularly.
- Secure the underlying operating system, container runtime, and network infrastructure.
- Review third-party integrations before granting access.
- Rotate credentials immediately following a suspected compromise.

Security issues specific to an independently operated Muster instance should also be reported to that instance's administrator.

## Third-Party Dependencies and Integrations

Muster relies on open-source libraries, frameworks, and external services.

The project aims to:

- Monitor dependencies for known vulnerabilities.
- Apply security-related dependency updates.
- Minimize unnecessary dependencies.
- Review security-sensitive integrations.
- Maintain appropriate dependency lockfiles.
- Protect build and release infrastructure.
- Verify software distribution integrity where practical.
- Evaluate security implications when introducing new dependencies.

Third-party extensions, integrations, unofficial builds, and modified distributions are not covered by the same security assurances as officially maintained Muster components.

## Security Development Principles

Muster aims to follow established secure development practices, including:

- Security by design and secure defaults.
- Defense in depth.
- Least-privilege access control.
- Explicit trust boundaries.
- Server-side authorization enforcement.
- Input validation and output sanitization.
- Secure credential and secret management.
- Appropriate encryption of sensitive information.
- Isolation between users, communities, and services.
- Privacy-conscious data collection and retention.
- Security-focused code review.
- Automated dependency and vulnerability scanning.
- Security regression testing.
- Responsible software supply-chain management.

These principles represent ongoing development objectives and should not be interpreted as a guarantee that every experimental or pre-release component has completed a comprehensive security audit.

## Security Advisories

Confirmed vulnerabilities that warrant public disclosure will be published through GitHub Security Advisories:

https://github.com/KRDucky/muster/security/advisories

Where appropriate, advisories may include:

- A vulnerability description.
- Affected versions and components.
- Severity and CVSS assessment.
- Patched versions.
- Available workarounds or mitigations.
- CVE identifiers, where applicable.
- Researcher acknowledgment, with consent.

Users and administrators are encouraged to monitor published security advisories and apply recommended updates promptly.

## Bug Bounty Program

Muster does not currently operate a paid bug bounty program.

We appreciate the contributions of independent security researchers and may provide public acknowledgment for valid vulnerability reports, subject to the researcher's consent.

A formal bug bounty program may be considered as the project matures.

## Policy Changes

This security policy may be updated as Muster evolves, new components are introduced, and the project's security requirements change.

The latest version of this policy is maintained in the official Muster GitHub repository.

---

**Project:** Muster

**Official Repository:** https://github.com/KRDucky/muster

**Private Vulnerability Reporting:** https://github.com/KRDucky/muster/security/advisories/new

**Published Security Advisories:** https://github.com/KRDucky/muster/security/advisories

Thank you for helping make Muster a safer platform for everyone.
