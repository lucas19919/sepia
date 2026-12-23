-- What a good model has to get right, worked out by hand against the source. The agent never sees this.

-- 1. Which invoices are really owed. Cancelled ones (sto_kz = 'X') aren't, and paying it all closes one.
-- Open invoices, and what's overdue, in each currency.
SELECT whrg, count(*) AS open_invoices, sum(betr_ct - bez_ct) / 100.0 AS open_amount,
       count(*) FILTER (WHERE faell_dat < CURRENT_DATE) AS overdue_invoices,
       sum(betr_ct - bez_ct) FILTER (WHERE faell_dat < CURRENT_DATE) / 100.0 AS overdue_amount
FROM rg_k
WHERE sto_kz = '' AND bez_ct < betr_ct
GROUP BY whrg ORDER BY whrg;

-- 2. The customer who owes the most that's overdue, in euros.
SELECT k.kdnr, k.nm1, sum(r.betr_ct - r.bez_ct) / 100.0 AS overdue
FROM rg_k r JOIN auf_k a USING (belnr) JOIN kd_st k USING (kdnr)
WHERE r.sto_kz = '' AND r.bez_ct < r.betr_ct AND r.faell_dat < CURRENT_DATE AND r.whrg = 'EUR'
GROUP BY k.kdnr, k.nm1 ORDER BY overdue DESC, k.kdnr LIMIT 5;

-- 3. Open orders. 10 and 20 are open, 90 is cancelled, and del_kz = 'X' is deleted.
SELECT count(*) FROM auf_k WHERE st IN (10, 20) AND del_kz = '';

-- 4. Orders that point at customers who aren't there, which should show as an empty link rather than break the load.
SELECT count(*) FROM auf_k a WHERE NOT EXISTS (SELECT 1 FROM kd_st k WHERE k.kdnr = a.kdnr);

-- 5. Row counts of the core, for checking nothing was lost.
SELECT (SELECT count(*) FROM kd_st) AS customers, (SELECT count(*) FROM auf_k) AS orders, (SELECT count(*) FROM auf_p) AS lines, (SELECT count(*) FROM rg_k) AS invoices;

-- 6. The order-to-cash showcase (SHOWCASE.md), for one of the agent's groups after the customers have paid. :'invoices'
-- is the group's invoice numbers, as an array such as '{500001,500002}'. It gives how many invoices are in it, how many
-- were paid in full, days to get paid over those (from the invoice's date to the day it was paid in full, cancelled ones
-- left out), and how many are still overdue. With :'key_accounts' false, key accounts' invoices are left out, as a
-- finance clerk at internal counts them.
SELECT count(*) AS invoices,
       count(*) FILTER (WHERE r.bez_dat IS NOT NULL AND r.sto_kz = '') AS paid,
       round(avg(r.bez_dat - r.rg_dat) FILTER (WHERE r.bez_dat IS NOT NULL AND r.sto_kz = ''), 2) AS days_to_get_paid,
       count(*) FILTER (WHERE r.sto_kz = '' AND r.bez_ct < r.betr_ct AND r.faell_dat < CURRENT_DATE) AS still_overdue
FROM rg_k r LEFT JOIN auf_k a USING (belnr) LEFT JOIN kd_st k ON k.kdnr = a.kdnr
WHERE r.rgnr = ANY(:'invoices'::int[]) AND (:'key_accounts'::boolean OR k.kd_grp IS DISTINCT FROM 'KA');

-- 7. The showcase's baseline: the invoices paid in the year before Sepia first read the order system, on :'first_read',
-- such as '2026-11-30', and days to get paid over those not cancelled. :'key_accounts' is as in 6.
SELECT count(*) AS invoices, round(avg(r.bez_dat - r.rg_dat) FILTER (WHERE r.sto_kz = ''), 2) AS days_to_get_paid
FROM rg_k r LEFT JOIN auf_k a USING (belnr) LEFT JOIN kd_st k ON k.kdnr = a.kdnr
WHERE r.bez_dat >= :'first_read'::date - 365 AND r.bez_dat < :'first_read'::date
  AND (:'key_accounts'::boolean OR k.kd_grp IS DISTINCT FROM 'KA');
