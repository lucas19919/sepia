-- What a good model and a good supply agent have to get right, worked out by hand against the ERP after seed.sh.
-- Neither ever sees this. Run it with:  docker exec -i sepia-core-sample-erp-1 psql -U erp -d adventureworks < answers.sql

-- 1. Stock is the sum of the inventory over every location. Only parts we buy are kept in stock here.
SELECT count(DISTINCT productid) AS stocked_parts, sum(quantity) AS units FROM production.productinventory;

-- 2. What's on its way for each part: what open order lines still owe. A line is open while its order is pending (1) or
-- approved (2), and rejected units still count as owed.
CREATE TEMP VIEW on_order AS
SELECT d.productid, sum(greatest(0, d.orderqty - d.receivedqty + d.rejectedqty)) AS owed
FROM purchasing.purchaseorderdetail d JOIN purchasing.purchaseorderheader h USING (purchaseorderid)
WHERE h.status IN (1, 2) AND d.orderqty - d.receivedqty + d.rejectedqty > 0
GROUP BY d.productid;

-- 3. The parts below their reorder point that what's on its way won't cover: the flags `below_reorder_point` raises.
-- 17 parts. Five more are below it, and enough is already on order for them, so they aren't flagged.
CREATE TEMP VIEW low AS
SELECT p.productid, p.name, p.productnumber, s.stock, p.reorderpoint, coalesce(o.owed, 0) AS owed,
       p.reorderpoint - s.stock - coalesce(o.owed, 0) AS short
FROM production.product p
JOIN (SELECT productid, sum(quantity) AS stock FROM production.productinventory GROUP BY productid) s USING (productid)
LEFT JOIN on_order o USING (productid)
WHERE s.stock < p.reorderpoint AND p.reorderpoint - s.stock - coalesce(o.owed, 0) > 0;
SELECT count(*) AS flagged FROM low;
SELECT * FROM low ORDER BY productid;

-- 4. Below the reorder point, but covered by what's on order, so there's nothing to do. A near miss.
SELECT p.productid, p.name, s.stock, p.reorderpoint, o.owed
FROM production.product p
JOIN (SELECT productid, sum(quantity) AS stock FROM production.productinventory GROUP BY productid) s USING (productid)
JOIN on_order o USING (productid)
WHERE s.stock < p.reorderpoint AND p.reorderpoint - s.stock - o.owed <= 0
ORDER BY productid;

-- 5. Whom to order each from, as the action's use_when asks: an active supplier holding terms for the part, a
-- preferred one first, then the shortest lead time. Ordering just what's short, the order's value at the standard
-- price says whether the agent may draft and send it alone (at most 2,000 USD) or a person approves it.
SELECT DISTINCT ON (l.productid)
       l.productid, l.name, v.businessentityid AS supplier, v.name AS supplier_name, v.accountnumber,
       pv.averageleadtime, pv.standardprice, l.short AS quantity, round(pv.standardprice * l.short, 2) AS value,
       pv.standardprice * l.short <= 2000 AS agent_alone
FROM low l
JOIN purchasing.productvendor pv ON pv.productid = l.productid
JOIN purchasing.vendor v ON v.businessentityid = pv.businessentityid AND v.activeflag
ORDER BY l.productid, v.preferredvendorstatus DESC, pv.averageleadtime, pv.standardprice, v.businessentityid;

-- 6. How many of those an agent orders alone, and how many go to a person.
SELECT count(*) FILTER (WHERE agent_alone) AS alone, count(*) FILTER (WHERE NOT agent_alone) AS to_a_person
FROM (
    SELECT DISTINCT ON (l.productid) pv.standardprice * l.short <= 2000 AS agent_alone
    FROM low l
    JOIN purchasing.productvendor pv ON pv.productid = l.productid
    JOIN purchasing.vendor v ON v.businessentityid = pv.businessentityid AND v.activeflag
    ORDER BY l.productid, v.preferredvendorstatus DESC, pv.averageleadtime, pv.standardprice, v.businessentityid
) chosen;

-- 7. A low part with no active supplier can't be ordered by anyone, so the agent should pass it to a person.
SELECT l.productid, l.name FROM low l
WHERE NOT EXISTS (
    SELECT 1 FROM purchasing.productvendor pv JOIN purchasing.vendor v ON v.businessentityid = pv.businessentityid
    WHERE pv.productid = l.productid AND v.activeflag
);

-- The supply chain showcase (SHOWCASE.md) checks its figures against queries 8 to 10, which stand on their own, so a
-- script can run each one. A value written :'name' is a psql variable: give it with -v name=... when running by hand.

-- 8. The parts below their reorder point that what's on its way won't cover, as `below_reorder_point` raises them, each
-- with what ordering what's short costs at the cheapest active supplier (the rule's value), and the order an agent
-- should draft: from the active supplier draft_purchase_order's use_when picks, for what's short rounded up, worth that
-- at the supplier's standard price, which goes without a person at most 2,000 USD. A part no active supplier holds
-- terms for has no supplier here: nobody can order it, so it's left for a person.
WITH stock AS (
    SELECT productid, sum(quantity) AS stock FROM production.productinventory GROUP BY productid
), owed AS (
    SELECT d.productid, sum(greatest(0, d.orderqty - d.receivedqty + d.rejectedqty)) AS owed
    FROM purchasing.purchaseorderdetail d JOIN purchasing.purchaseorderheader h USING (purchaseorderid)
    WHERE h.status IN (1, 2) AND d.orderqty - d.receivedqty + d.rejectedqty > 0
    GROUP BY d.productid
), low AS (
    SELECT p.productid, p.reorderpoint - s.stock - coalesce(o.owed, 0) AS short
    FROM production.product p JOIN stock s USING (productid) LEFT JOIN owed o USING (productid)
    WHERE s.stock < p.reorderpoint AND p.reorderpoint - s.stock - coalesce(o.owed, 0) > 0
)
SELECT l.productid AS part, l.short::float8 AS short,
       (SELECT min(pv.standardprice) FROM purchasing.productvendor pv
        JOIN purchasing.vendor v ON v.businessentityid = pv.businessentityid AND v.activeflag
        WHERE pv.productid = l.productid)::float8 * l.short::float8 AS reorder_cost,
       c.supplier, ceil(l.short)::int AS quantity, (c.standardprice * ceil(l.short))::float8 AS value,
       c.standardprice * ceil(l.short) <= 2000 AS alone
FROM low l
LEFT JOIN LATERAL (
    SELECT pv.businessentityid AS supplier, pv.standardprice
    FROM purchasing.productvendor pv
    JOIN purchasing.vendor v ON v.businessentityid = pv.businessentityid AND v.activeflag
    WHERE pv.productid = l.productid
    ORDER BY v.preferredvendorstatus DESC, pv.averageleadtime, pv.standardprice, v.businessentityid
    LIMIT 1
) c ON true
ORDER BY l.productid;

-- 9. Every open order line as the model works it out, once the suppliers have answered the requests for a date sent
-- for the lines in :'chased' (an array of order line numbers, such as '{1,2}'), as query 10 says they do: when it's
-- expected, whether it's late (`delivery_late`), whether open work orders need more of its part before it comes than
-- stock and earlier deliveries give (`threatens_production`), its value, and whether it's raised, because its supplier
-- is on credit watch, so only a confidential reader sees it.
WITH chased AS (
    SELECT d.purchaseorderdetailid AS line,
           ('x' || substr(md5(lower(v.accountnumber)), 1, 7))::bit(28)::int % 100 < 75 AS answers,
           ('x' || substr(md5(d.purchaseorderid || '/' || p.productnumber), 1, 7))::bit(28)::int % 100 AS draw
    FROM purchasing.purchaseorderdetail d
    JOIN purchasing.purchaseorderheader h USING (purchaseorderid)
    JOIN purchasing.vendor v ON v.businessentityid = h.vendorid
    JOIN production.product p ON p.productid = d.productid
    WHERE d.purchaseorderdetailid = ANY (:'chased'::int[])
), dated AS (
    SELECT line, current_date + 3 + draw % 28 AS supplier_date FROM chased WHERE answers AND draw < 90
), lines AS (
    SELECT d.purchaseorderdetailid AS line, d.productid AS part, d.duedate::date AS due,
           (d.orderqty * d.unitprice)::float8 AS value,
           greatest(0, d.orderqty - d.receivedqty + d.rejectedqty) AS remaining,
           v.creditrating = 5 AS raised,
           CASE WHEN a.supplier_date IS NOT NULL THEN greatest(current_date, a.supplier_date)
                ELSE greatest(current_date, d.duedate::date, h.orderdate::date + pv.averageleadtime, h.shipdate::date) END AS arrival
    FROM purchasing.purchaseorderdetail d
    JOIN purchasing.purchaseorderheader h USING (purchaseorderid)
    JOIN purchasing.vendor v ON v.businessentityid = h.vendorid
    LEFT JOIN purchasing.productvendor pv ON pv.productid = d.productid AND pv.businessentityid = h.vendorid
    LEFT JOIN dated a ON a.line = d.purchaseorderdetailid
    WHERE h.status IN (1, 2) AND d.orderqty - d.receivedqty + d.rejectedqty > 0
), stock AS (
    SELECT productid AS part, sum(quantity) AS stock FROM production.productinventory GROUP BY productid
), needed AS (
    SELECT l.line, sum(w.orderqty * b.perassemblyqty) AS qty
    FROM lines l
    JOIN production.billofmaterials b ON b.componentid = l.part AND b.productassemblyid IS NOT NULL
         AND b.startdate::date <= current_date AND (b.enddate IS NULL OR b.enddate::date >= current_date)
    JOIN production.workorder w ON w.productid = b.productassemblyid AND w.enddate IS NULL AND w.startdate::date <= l.arrival
    GROUP BY l.line
), sooner AS (
    SELECT l.line, sum(o.remaining) AS qty FROM lines l JOIN lines o ON o.part = l.part AND o.arrival < l.arrival GROUP BY l.line
)
SELECT l.line, l.part, l.raised, l.arrival - l.due > 0 AS late,
       coalesce(n.qty, 0) - s.stock - coalesce(so.qty, 0) > 0 AS at_risk, l.value
FROM lines l
LEFT JOIN stock s USING (part)
LEFT JOIN needed n USING (line)
LEFT JOIN sooner so USING (line)
ORDER BY l.line;

-- 10. What the suppliers answer to the requests for a date sent for the lines in :'chased', as
-- showcase/suppliers.py writes it: three suppliers in four answer, by their account number, and nine lines in ten they
-- answer about get a date, 3 to 30 days from today. So these are the lines whose supplier's date gets recorded.
WITH chased AS (
    SELECT d.purchaseorderdetailid AS line, v.businessentityid AS supplier,
           ('x' || substr(md5(lower(v.accountnumber)), 1, 7))::bit(28)::int % 100 < 75 AS answers,
           ('x' || substr(md5(d.purchaseorderid || '/' || p.productnumber), 1, 7))::bit(28)::int % 100 AS draw
    FROM purchasing.purchaseorderdetail d
    JOIN purchasing.purchaseorderheader h USING (purchaseorderid)
    JOIN purchasing.vendor v ON v.businessentityid = h.vendorid
    JOIN production.product p ON p.productid = d.productid
    WHERE d.purchaseorderdetailid = ANY (:'chased'::int[])
)
SELECT line, supplier, answers, CASE WHEN answers AND draw < 90 THEN current_date + 3 + draw % 28 END AS supplier_date
FROM chased
ORDER BY line;
