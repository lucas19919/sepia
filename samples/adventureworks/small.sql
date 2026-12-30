-- Cuts a copy of AdventureWorks, never `adventureworks` itself, down to a few hundred rows for the worker's sync tests.
-- Every link the model reads still finds its target, so nothing extra goes to quarantine. Rows outside these tables may
-- point at parts that are gone: `session_replication_role` leaves the foreign keys unchecked.

SET session_replication_role = replica;

CREATE TEMP TABLE keep_vendor AS
    SELECT businessentityid FROM purchasing.vendor
    WHERE businessentityid IN (SELECT businessentityid FROM purchasing.vendor ORDER BY businessentityid LIMIT 16)
       OR creditrating = 5;

CREATE TEMP TABLE keep_order AS
    SELECT purchaseorderid FROM (
        SELECT purchaseorderid, row_number() OVER (PARTITION BY vendorid ORDER BY purchaseorderid) AS n
        FROM purchasing.purchaseorderheader
        WHERE vendorid IN (SELECT businessentityid FROM keep_vendor)
    ) o WHERE n <= 4
    UNION
    SELECT purchaseorderid FROM (
        SELECT purchaseorderid FROM purchasing.purchaseorderheader WHERE status = 3 ORDER BY purchaseorderid LIMIT 6
    ) r;

INSERT INTO keep_vendor
    SELECT DISTINCT vendorid FROM purchasing.purchaseorderheader
    WHERE purchaseorderid IN (SELECT purchaseorderid FROM keep_order)
      AND vendorid NOT IN (SELECT businessentityid FROM keep_vendor);

CREATE TEMP TABLE keep_product AS
    SELECT DISTINCT productid FROM purchasing.purchaseorderdetail
    WHERE purchaseorderid IN (SELECT purchaseorderid FROM keep_order);

INSERT INTO keep_product
    SELECT DISTINCT productassemblyid FROM (
        SELECT productassemblyid FROM production.billofmaterials
        WHERE componentid IN (SELECT productid FROM keep_product) AND productassemblyid IS NOT NULL
        ORDER BY billofmaterialsid LIMIT 12
    ) b
    WHERE productassemblyid NOT IN (SELECT productid FROM keep_product);

CREATE TEMP TABLE keep_work AS
    SELECT workorderid FROM (
        SELECT workorderid, row_number() OVER (PARTITION BY productid ORDER BY workorderid) AS n
        FROM production.workorder
        WHERE productid IN (SELECT productid FROM keep_product)
    ) w WHERE n <= 2
    UNION
    SELECT workorderid FROM (SELECT workorderid FROM production.workorder ORDER BY workorderid LIMIT 10) f;

INSERT INTO keep_product
    SELECT DISTINCT productid FROM production.workorder
    WHERE workorderid IN (SELECT workorderid FROM keep_work)
      AND productid NOT IN (SELECT productid FROM keep_product);

DELETE FROM purchasing.purchaseorderdetail WHERE purchaseorderid NOT IN (SELECT purchaseorderid FROM keep_order);
DELETE FROM purchasing.purchaseorderheader WHERE purchaseorderid NOT IN (SELECT purchaseorderid FROM keep_order);
DELETE FROM purchasing.productvendor
    WHERE businessentityid NOT IN (SELECT businessentityid FROM keep_vendor)
       OR productid NOT IN (SELECT productid FROM keep_product);
DELETE FROM purchasing.vendor WHERE businessentityid NOT IN (SELECT businessentityid FROM keep_vendor);
DELETE FROM production.workorderrouting WHERE workorderid NOT IN (SELECT workorderid FROM keep_work);
DELETE FROM production.workorder WHERE workorderid NOT IN (SELECT workorderid FROM keep_work);
DELETE FROM production.billofmaterials
    WHERE componentid NOT IN (SELECT productid FROM keep_product)
       OR (productassemblyid IS NOT NULL AND productassemblyid NOT IN (SELECT productid FROM keep_product));
DELETE FROM production.productinventory WHERE productid NOT IN (SELECT productid FROM keep_product);
DELETE FROM production.product WHERE productid NOT IN (SELECT productid FROM keep_product);

RESET session_replication_role;
ANALYZE;
