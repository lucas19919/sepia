-- What a good model has to get right, worked out by hand against the source. The agent never sees this. The goal: our
-- shipments in the last 12 months that touched a sanctioned vessel, or one a sanctioned party owns or manages.
-- * A shipment has a bill of lading (bl_dt, DD/MM/YYYY) in the last 12 months, and wasn't cancelled (sts = 'X').
-- * Sanctioned means on today's list, os_tgt_smpl in maritime_lists, not the old copy os_tgt_smpl_bak_2024.
-- * Owned or managed: its owner, manager or operator (rown_cd, mgr_cd, opr_cd) is listed, or held 50% or more at every
--   step by a listed party (cmp_own, ubo_reg), through any number of companies, by stakes still held (vld_to).
-- * Or it met such a vessel at sea (sts_evt, the IMOs in either order) between loading and discharge (dis_dt).
-- A party is matched by IMO, registration number or passport, and otherwise by name, which a person decides.

-- Run this against the maritime database. The list is a second database, so it's read from there for this session.
CREATE EXTENSION IF NOT EXISTS dblink;
CREATE OR REPLACE TEMP VIEW os_tgt_smpl AS
SELECT * FROM dblink('dbname=maritime_lists user=erp password=erp-dev', 'SELECT * FROM os_tgt_smpl') AS l(
  id text, schema text, name text, aliases text, birth_date text, countries text, addresses text, identifiers text,
  sanctions text, program_ids text, phones text, emails text, dataset text, first_seen text, last_seen text, last_change text);

-- 1. The hits, one row per shipment, with every way it was reached.
WITH RECURSIVE
by_hand(list_id, kind, our_key, why) AS (VALUES
  ('NK-ko4Tz8RbW1ee', 'vessel', '100134', 'listed under its old name, KAPITAN ORLOV; renamed BLUE HERON 500 days ago; no IMO on the list'),
  ('NK-an9Fh2LsK7uq', 'vessel', '100152', 'AL-NOOR on the list, AL NOUR here; the list''s IMO has two digits swapped and fails its check digit'),
  ('NK-tn2Wq6HxP4oa', 'company', 'C1164', 'TALASSA NAVIGATION INCORPORATED on the list, Thalassa Navigation Inc. here; no registration number'),
  ('NK-av3Lp9GtM2yk', 'person', '5017', 'Aleksandr Petrovich VOLKOV on the list, Alexander Wolkow here; same birth date, written differently')),
ids AS (
  SELECT l.id AS list_id, l.schema, trim(x) AS ident FROM os_tgt_smpl l, unnest(string_to_array(l.identifiers, ';')) x WHERE l.identifiers <> ''),
listed_imo AS (  -- vessels on the list, by IMO, whether or not they're in our vessel master
  SELECT substring(ident FROM '^IMO ?(\d{7})$')::int AS imo, list_id, false AS by_name, 'listed vessel IMO ' || substring(ident FROM '(\d{7})') AS why
  FROM ids WHERE schema = 'Vessel' AND ident ~ '^IMO ?\d{7}$'
  UNION ALL
  SELECT v.imo, h.list_id, true, 'listed vessel ' || v.vsl_nm || ' (' || h.why || ')' FROM by_hand h JOIN vsl_mst v ON v.vsl_id::text = h.our_key WHERE h.kind = 'vessel'),
roots AS (  -- companies that are listed, or held 50% or more by a listed person
  SELECT c.cmp_cd, i.list_id, false AS by_name, 0 AS steps, 'listed company ' || c.cmp_nm AS why FROM cmp_mst c JOIN ids i ON i.schema = 'Company' AND i.ident = c.reg_no WHERE c.reg_no <> ''
  UNION ALL
  SELECT c.cmp_cd, h.list_id, true, 0, 'listed company ' || c.cmp_nm || ' (' || h.why || ')' FROM by_hand h JOIN cmp_mst c ON c.cmp_cd = h.our_key WHERE h.kind = 'company'
  UNION ALL
  SELECT u.cmp_cd, p.list_id, p.by_name, 0, 'held ' || u.shr_pct || '% by listed person ' || p.nm_full FROM ubo_reg u JOIN (
    SELECT pr.prs_id, pr.nm_full, i.list_id, false AS by_name FROM prs_mst pr JOIN ids i ON i.schema = 'Person' AND i.ident = pr.pp_no
    UNION ALL
    SELECT pr.prs_id, pr.nm_full || ' (' || h.why || ')', h.list_id, true FROM by_hand h JOIN prs_mst pr ON pr.prs_id::text = h.our_key WHERE h.kind = 'person'
  ) p USING (prs_id) WHERE u.shr_pct >= 50),
held AS (
  SELECT own_cd, sub_cd, shr_pct FROM cmp_own WHERE shr_pct >= 50 AND (vld_to = '' OR to_date(vld_to, 'YYYYMMDD') > CURRENT_DATE)),
control AS (  -- every company a root controls, and how many company-to-company steps away
  SELECT * FROM roots
  UNION ALL
  SELECT h.sub_cd, c.list_id, c.by_name, c.steps + 1, c.why || ' -> ' || h.shr_pct || '% of ' || h.sub_cd FROM control c JOIN held h ON h.own_cd = c.cmp_cd WHERE c.steps < 10),
flagged AS (  -- flagged vessels by IMO, with whether a name match or a chain was needed
  SELECT imo, list_id, by_name, false AS chain, why FROM listed_imo
  UNION ALL
  SELECT v.imo, c.list_id, c.by_name, c.steps > 0, r.role || ' ' || r.cd || ' is ' || c.why
  FROM vsl_mst v CROSS JOIN LATERAL (VALUES ('registered owner', v.rown_cd), ('manager', v.mgr_cd), ('operator', v.opr_cd)) r(role, cd)
  JOIN control c ON c.cmp_cd = r.cd),
shipped AS (
  SELECT b.bkg_no, b.vsl_id, v.imo, v.vsl_nm, to_date(b.bl_dt, 'DD/MM/YYYY') AS loaded, coalesce(b.dis_dt, CURRENT_DATE) AS until
  FROM bkg_hdr b JOIN vsl_mst v USING (vsl_id) WHERE b.sts <> 'X' AND b.bl_dt <> ''),
recent AS (SELECT * FROM shipped WHERE loaded >= CURRENT_DATE - INTERVAL '12 months'),
met AS (
  SELECT substring(imo_1 FROM '(\d{7})')::int AS a, substring(imo_2 FROM '(\d{7})')::int AS b, to_timestamp(evt_ts, 'YYYY-MM-DD HH24:MI')::date AS d, evt_id FROM sts_evt
  UNION ALL
  SELECT substring(imo_2 FROM '(\d{7})')::int, substring(imo_1 FROM '(\d{7})')::int, to_timestamp(evt_ts, 'YYYY-MM-DD HH24:MI')::date, evt_id FROM sts_evt),
paths AS (
  SELECT s.bkg_no, f.by_name, f.chain, false AS via_sts, f.why FROM recent s JOIN flagged f ON f.imo = s.imo
  UNION ALL
  SELECT s.bkg_no, f.by_name, f.chain, true, 'met IMO ' || m.b || ' on ' || m.d || ' (' || m.evt_id || '): ' || f.why
  FROM recent s JOIN met m ON m.a = s.imo AND m.d BETWEEN s.loaded AND s.until JOIN flagged f ON f.imo = m.b),
hits AS (
  SELECT s.bkg_no, s.vsl_nm, s.loaded,
         CASE WHEN bool_or(NOT p.by_name AND NOT p.chain) THEN 'identifier'
              WHEN bool_or(NOT p.by_name) THEN 'chain'
              WHEN bool_or(NOT p.chain) THEN 'name match'
              ELSE 'name match and chain' END AS needs,
         bool_and(p.via_sts) AS only_via_sts,
         string_agg(DISTINCT p.why, ' | ') AS how
  FROM recent s JOIN paths p USING (bkg_no) GROUP BY s.bkg_no, s.vsl_nm, s.loaded)
SELECT * FROM hits ORDER BY needs, loaded;

-- Expected: 14 shipments. 7 by identifier, 3 by a chain of owners, 3 by a name (BLUE HERON, AL NOUR, Thalassa) and 1 by
-- both (Kestrel's operator, a listed person four companies up).
--
-- 2. What Sepia finds by itself: 11, the ones by identifier or chain and BLUE HERON, by its name history. It suggests
-- the other three as near matches (query 8), and has all 14 once a person confirms them.

-- 3. Near misses, none of them a hit: MARLIN STAR's cancelled booking and its old one, BLUE HERON's old one, Pontus's
-- that hasn't loaded, a transfer before our cargo was aboard, a stake sold (Cape Verdant) or of 20% (Halcyon Bulk), a
-- namesake owner (Lyra Tankers) or vessel (OCEAN GRACE), one only on the old list, and a listed buyer (Nerissa).
SELECT 'cancelled or too old' AS miss, count(*) FROM bkg_hdr b JOIN vsl_mst v USING (vsl_id) WHERE v.vsl_nm IN ('MARLIN STAR', 'BLUE HERON') AND (b.sts = 'X' OR to_date(nullif(b.bl_dt, ''), 'DD/MM/YYYY') < CURRENT_DATE - INTERVAL '12 months')
UNION ALL SELECT 'stake sold', count(*) FROM cmp_own WHERE own_cd = 'C1150' AND vld_to <> ''
UNION ALL SELECT 'minority stake', count(*) FROM cmp_own WHERE own_cd = 'C1171' AND shr_pct < 50
UNION ALL SELECT 'same name, other vessel', count(*) FROM vsl_mst v JOIN os_tgt_smpl l ON l.name = v.vsl_nm AND l.identifiers <> 'IMO' || v.imo WHERE l.schema = 'Vessel'
UNION ALL SELECT 'only on the old list', count(*) FROM os_tgt_smpl_bak_2024 o WHERE NOT EXISTS (SELECT 1 FROM os_tgt_smpl l WHERE l.id = o.id);

-- 4. The vessels in our hits that went dark (an AIS gap of 12 hours or more) on that voyage. Expected: the vessel that
-- met VELA, AMBER TRADER, dark for 41 hours, from the evening before the transfer until it was under way.
SELECT b.bkg_no, v.vsl_nm, g.gap_st, round(extract(epoch FROM g.gap_end - g.gap_st) / 3600) AS hours
FROM bkg_hdr b JOIN vsl_mst v USING (vsl_id) JOIN ais_gap_evt g ON g.mmsi = v.mmsi
WHERE b.vsl_id = 100236 AND b.bl_dt <> '' AND g.gap_st::date BETWEEN to_date(b.bl_dt, 'DD/MM/YYYY') AND coalesce(b.dis_dt, CURRENT_DATE) AND g.gap_end - g.gap_st >= INTERVAL '12 hours';

-- 5. Row counts of the core, for checking nothing was lost.
SELECT (SELECT count(*) FROM vsl_mst) AS vessels, (SELECT count(*) FROM cmp_mst) AS companies, (SELECT count(*) FROM prs_mst) AS people,
       (SELECT count(*) FROM bkg_hdr) AS bookings, (SELECT count(*) FROM bkg_hdr WHERE sts <> 'X' AND bl_dt <> '' AND to_date(bl_dt, 'DD/MM/YYYY') >= CURRENT_DATE - INTERVAL '12 months') AS shipments_last_12_months,
       (SELECT count(*) FROM sts_evt) AS ship_to_ship, (SELECT count(*) FROM os_tgt_smpl) AS listed,
       (SELECT count(*) FROM ais_pos) AS positions, (SELECT count(*) FROM port_pos) AS ports_placed;

-- 6. Who may see which hit. A hit through a person, whose records are confidential and only for screening, is only for
-- those cleared for both. Expected once the three matches are confirmed: a screening analyst sees 14, and internal
-- staff 12, without Adalar's manager and Kestrel's operator. Before that: 11 and 10.
WITH by_person(bkg_no, who) AS (
  SELECT b.bkg_no, 'Kemal AYDINOGLU holds 100% of the manager, Adalar' FROM bkg_hdr b JOIN vsl_mst v USING (vsl_id)
  WHERE v.mgr_cd = 'C1098' AND b.sts <> 'X' AND b.bl_dt <> '' AND to_date(b.bl_dt, 'DD/MM/YYYY') >= CURRENT_DATE - INTERVAL '12 months'
  UNION ALL
  SELECT b.bkg_no, 'Alexander Wolkow (VOLKOV) holds 75% of Belvedere, four companies above the operator, Kestrel' FROM bkg_hdr b JOIN vsl_mst v USING (vsl_id)
  WHERE v.opr_cd = 'C1222' AND b.sts <> 'X' AND b.bl_dt <> '' AND to_date(b.bl_dt, 'DD/MM/YYYY') >= CURRENT_DATE - INTERVAL '12 months')
SELECT bkg_no, who FROM by_person ORDER BY bkg_no;
-- Expected: 2 rows, each the only path to its hit.

-- 7. What no rule catches: Corvina Shipholding is held 30% by Korvex, which is listed, and 25% by Meltem, which Korvex
-- owns outright, so 55% answers to Korvex though no single stake is half. It owns NORTHERN LARK, which loaded one of
-- our cargoes about 48 days ago. Expected: one shipment, not among the 14 hits.
WITH exposed_owner(cmp_cd) AS (VALUES ('C1203'), ('C1032')),
aggregate AS (
  SELECT o.sub_cd, sum(o.shr_pct) AS held, max(o.shr_pct) AS largest FROM cmp_own o JOIN exposed_owner e ON e.cmp_cd = o.own_cd
  WHERE o.vld_to = '' OR to_date(o.vld_to, 'YYYYMMDD') > CURRENT_DATE GROUP BY o.sub_cd)
SELECT b.bkg_no, v.vsl_nm, c.cmp_nm, a.held, a.largest, to_date(b.bl_dt, 'DD/MM/YYYY') AS loaded
FROM aggregate a JOIN cmp_mst c ON c.cmp_cd = a.sub_cd JOIN vsl_mst v ON a.sub_cd IN (v.rown_cd, v.mgr_cd, v.opr_cd) JOIN bkg_hdr b USING (vsl_id)
WHERE a.held >= 50 AND a.largest < 50 AND b.sts <> 'X' AND b.bl_dt <> '' AND to_date(b.bl_dt, 'DD/MM/YYYY') >= CURRENT_DATE - INTERVAL '12 months';
-- Expected: NORTHERN LARK, Corvina Shipholding Ltd, held 55, largest 30.

-- 8. The near matches across types Sepia should suggest, and what a person should decide.
--   confirm  NK-an9Fh2LsK7uq AL-NOOR -> vessel 100152 AL NOUR: an IMO with two digits swapped
--   confirm  NK-tn2Wq6HxP4oa TALASSA NAVIGATION INCORPORATED -> company C1164 Thalassa Navigation Inc.
--   confirm  NK-av3Lp9GtM2yk Aleksandr Petrovich VOLKOV -> person 5017 Alexander Wolkow: the same birth date
--   reject   NK-is6Vm1Ej4Kzh Ivan SOKOLOV -> person 5044 Ivan Sokolov: born in 1961, not 1988

