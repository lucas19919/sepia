# A maritime source

A made-up system of a firm that charters ships and trades cargo, so Sepia is checked on more than one kind of business.
It shares nothing with [samples/unseen](../unseen). It holds the
vendor's vessel master (IMO numbers, MMSI, flags, and names that changed, so an old name sits in older rows), the
companies that own, manage and operate those vessels, who owns those companies (up to four levels, with people at the
top), our bookings, port calls, ship-to-ship transfers with where they were, gaps in AIS, the ports with where they are, AIS
positions for one voyage, crew, and a sanctions list.

Like `unseen`, it's cryptic (`vsl_mst`, `cmp_own`, `bkg_hdr`, `sts_evt`), declares no keys or links, and most of its 96
tables don't matter: job logs, config, import leftovers, an old vessel master, a booking backup, an archive, and an old
copy of the sanctions list with a vessel that's since been delisted. Dates are often text, in three shapes. IMO numbers
are written three ways. It also holds what shouldn't come along: crew and owners' passport numbers, emails, phone
numbers and password hashes.

**The sanctions list is a second source:** the list vendor's daily file, `targets.simple.csv`, shaped like an
OpenSanctions `targets.simple` export (names, `;`-separated aliases and identifiers, the programme and listing date in
`sanctions`), in a folder of its own. The file connector reads it with its ready profile for that export, as
`model/connectors/lists.yaml` says, so every column is text and `id` is the key. The same list is also in a database of
its own, `maritime_lists`, as `os_tgt_smpl`, which the answer key reads. Its names are partly misspelt and transliterated, one vessel is listed under the name it had before it
was renamed, and one IMO on it has two digits the wrong way round. The ERP keeps an old copy someone imported,
`os_tgt_smpl_bak_2024`.

```bash
py -3 samples/maritime/seed.py                          # the databases, and the list's file in data/maritime/lists
py -3 samples/maritime/seed.py --lists-folder DIR       # the same, with the list's file in DIR
py -3 samples/maritime/seed.py --lists-only DIR         # only the list's file, touching no database
```

It goes into two databases on the `sample-erp` container, `maritime` and `maritime_lists`, and the list's file. It's the
same on every run, apart from dates, which count back from today. The model reads the ERP and the file as the sources
`erp` and `lists`: `SEPIA_SOURCE_ERP_DSN` holds the ERP's login, and `SEPIA_SOURCE_LISTS_DSN` the folder's path. The
browser tests serve it with the folder `data/e2e/maritime-lists`, and `docker compose up` with `/sepia/data/lists`.

The goal to onboard it with:

> Find our shipments that touched a sanctioned vessel, or a vessel owned or managed by a sanctioned company or person,
> directly or through a ship-to-ship transfer, in the last 12 months.

[answers.sql](answers.sql) holds the right answer, worked out by hand: 14 shipments. It runs against `maritime` and
reads the list from `maritime_lists` with `dblink`. For each it says what finding it
takes: an exact identifier (7), following an ownership chain of unknown length (3), matching a name (3), or both (1),
and it lists the near misses a careless model would count. Chains Sepia follows with `reachable`: the model's
`Company.exposed` looks up to six companies above, where the onboarding first wrote three levels by hand. Names it
suggests as possible matches across types: AL-NOOR may be AL NOUR, TALASSA may be Thalassa, and VOLKOV may be
Alexander Wolkow, which a screening analyst confirms in Decisions, and an Ivan SOKOLOV who's someone else, which they
reject (query 8). Once confirmed, Sepia has all 14. Each hit is seen at its path's clearance: the two that run through
a person are only for those cleared for confidential and screening, and internal staff see the other 12 (query 6).

Passport numbers are as closely held as people: whoever is cleared for confidential and screening may read them, since
a list entry matched on one would tell them anyway.

The [screening showcase](SHOWCASE.md) runs all of it from one command: the near matches confirmed, the hits at two
clearances, a board and a routed inbox, and a goal agent that finds a shipment no rule catches. Corvina Shipholding is
held 30% by Korvex, which is listed, and 25% by a company Korvex owns, so listed parties control it though no single
stake is half, and it owns a vessel that carried one of our cargoes last month (query 7). `tests/agent/onboarding_maritime.py` onboards it, and the model never sees that file.
