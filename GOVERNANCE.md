# Governance

How Muster is run, and how it carries on if the people running it change.

## Roles

- **Contributors** send changes, reports, translations or documentation.
- **Maintainers** review and merge. They are listed below.
- **The lead maintainer** settles disagreements and appoints maintainers, within
  the [Community Edition charter](COMMUNITY_EDITION.md). The charter ranks above
  every role here, the lead included.

| Maintainer | Role |
| --- | --- |
| Ian comings (@KRDucky) | Lead maintainer |

## Decisions

Everyday changes need one maintainer's approval. These need a public issue or
pull request open for at least 14 days, and the approval of the lead and a
majority of the maintainers:

- changes to this file, the charter, the trademark policy or contribution terms;
- allowing a new kind of licence for dependencies;
- giving a company or foundation control of any project asset.

No process can weaken sections 1 to 6 of the charter.

## Companies

A company may employ maintainers and sponsor work. It gets no extra vote for
doing so. Once there are three or more maintainers, no more than half may work
for the same employer or its affiliates. Maintainers disclose who pays them for
work on Muster.

Memberships, sponsorships, accelerators and similar deals must not grant rights
over Muster's code, name or roadmap. Any that affect the project are disclosed
in this repository.

## Project assets

The repository, container registry, domains, release signing keys and official
indexer are held for the project. As soon as there is a second maintainer, at
least two people must be able to recover each of them.

## Succession

- A lead who steps down names a successor from the maintainers, who accepts the
  charter in public first.
- If the lead is unreachable for 90 days, the maintainers choose a new lead by
  majority.
- If there are no other maintainers, anyone may fork and continue the project
  under the AGPL and the "Continuing the project" section of
  [`TRADEMARKS.md`](TRADEMARKS.md).
- Muster may move to a non-profit foundation that accepts the charter.
