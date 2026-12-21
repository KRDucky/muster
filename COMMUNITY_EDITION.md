# Community Edition charter

Muster will always have a free, complete, self-hosted Community Edition. This
holds whoever maintains, funds, sells or owns the project.

## 1. The Community Edition is Muster

There is one codebase, one server image and one set of clients. The Community
Edition is that build, whole. It is not a trial, a cut-down build or an older
version.

## 2. What is guaranteed

Every official release must be available as a Community Edition that:

1. **Is free software**, all of it, under AGPL-3.0-or-later.
2. **Is complete.** It has the same core function as any paid or hosted
   offering. Core function means:
   - accounts, sign-in, communities, roles, permissions and moderation;
   - text channels, direct messages, forums, files, emotes and search;
   - voice, video, screen sharing, calls and streaming;
   - calendars, documents, pages, polls, tasks and forms;
   - bots, webhooks, automations, imports and the public API;
   - instance administration, discovery, Interconnect and running an indexer;
   - the web and desktop clients;
   - all security features and fixes, sign-in security and audit logs included;
   - **anything else that has ever shipped in an official release.**
3. **Runs on the owner's own hardware** with no licence key, activation,
   mandatory account, call home, or limit on users, communities or features.
   Limits exist only where the server's operator sets them.
4. **Depends on nothing proprietary.** No core function may need a service that
   only one company runs. Optional links to outside services, such as Steam
   sign-in or Twitch players, are fine.
5. **Can be built by anyone.** The source, build scripts, Dockerfiles, release
   workflows and deployment files stay public, and are enough to build what is
   released. Only signing keys and credentials may be private.
6. **Is released first or at the same time.** Features and security fixes never
   reach a paid or hosted offering before the Community Edition.
7. **Lets people leave.** Operators keep full access to their own database and
   files, in the formats the public code reads. A hosted offering must hand its
   customers the same, so they can move to their own server.

## 3. The ratchet

What is in the Community Edition stays in it. A feature may be replaced, or
retired for everyone for technical or security reasons. It may never be removed
from the Community Edition and offered for money.

## 4. What a company may do

Companies are welcome to adopt, fund and earn money from Muster. They may sell:

- hosting and managed servers;
- support, service-level agreements, training and consulting;
- hardware with Muster installed;
- development of new features, which are released under the AGPL;
- separate programs that talk to Muster only through its public, documented
  API, which every other program can use on the same terms.

An "Enterprise" offering may therefore be the same software with services
around it. It may not be a different, closed Muster.

## 5. What no one may do in this project

- Accept code into Muster that is not under AGPL-3.0-or-later or a licence
  compatible with it, including "enterprise" folders under other terms.
- Require a contributor licence agreement, copyright assignment or anything
  else that lets one party relicense other people's contributions.
- Put core function behind a key, a subscription or an account with a vendor.
- Move the build system, release process or security fixes out of public view
  (embargoed vulnerabilities excepted, until disclosure).

## 6. The copyright holder's pledge

Anyone who holds copyright in a large part of Muster could, on their own, offer
that part under other terms as well. To close that gap, the founding copyright
holder, by adopting this charter, pledges irrevocably:

1. not to license their Muster code to anyone under terms other than
   AGPL-3.0-or-later, apart from copies already published under MIT;
2. to transfer their copyright, the project's names, domains, repositories,
   package registries or signing keys only to someone who first accepts this
   whole charter in writing, this pledge included, and publishes that
   acceptance in this repository;
3. that every user and contributor may rely on this pledge.

## 7. If the project changes hands

A new owner or lead maintainer must publish their acceptance (a pull request
adding their name to the list below is enough) before receiving control.

If an owner breaks this charter, the community should fork the last conforming
version. The licence already permits it, and [`TRADEMARKS.md`](TRADEMARKS.md)
lets that fork say plainly that it continues Muster.

## 8. Changing this charter

Clarifications and stronger guarantees follow [`GOVERNANCE.md`](GOVERNANCE.md).
Sections 1 to 6 may not be weakened, by any process. A change that weakens them
makes the result a different project, which should not be called Muster.

## 9. What enforces this

Be clear about which parts have legal force:

| Protection | What it does | Force |
| --- | --- | --- |
| AGPL-3.0 | Anyone who distributes Muster, or runs a modified version for others over a network, must offer the source under the same licence. Published versions stay free forever. | Copyright licence, enforceable by the copyright holders |
| No CLA (DCO only) | Once several people hold copyright, nobody can relicense the whole without all of them. | Follows from copyright; stronger with each contributor |
| Section 6 pledge | Covers the time when one person holds most of the copyright. | A public promise meant to be relied on; untested in court |
| The rest of this charter | Binds how the official project is run. | Project policy, and a condition of using the name |

The charter adds no conditions to the AGPL, and could not: the AGPL lets
recipients ignore further restrictions. So it cannot make a company that forks
Muster offer a complete edition. The AGPL still makes that company share its
changes, which is what keeps every fork open.

## Accepted by

| Name | Role | Date |
| --- | --- | --- |
| Ian comings (KRDucky) | Founder and copyright holder | On merging this file |
