-- AdventureWorks' stock, which its dump doesn't hold: production.productinventory, shaped like AdventureWorks' own, with
-- one row for each part we buy and each stock location it's kept in. The quantities come from each part's number, so
-- every restore gives the same stock. One purchased part in twelve holds a third of its reorder point, and the rest hold
-- more than it. answers.sql says what that means. seed.sh runs it after restoring the dump, and so does the showcase's
-- own seed (showcase/seed.sh).
CREATE TABLE production.productinventory (
    productid integer NOT NULL REFERENCES production.product (productid),
    locationid smallint NOT NULL REFERENCES production.location (locationid),
    shelf text NOT NULL,
    bin smallint NOT NULL,
    quantity smallint NOT NULL DEFAULT 0,
    rowguid uuid NOT NULL,
    modifieddate timestamp NOT NULL,
    PRIMARY KEY (productid, locationid)
);
-- What we buy is kept in the tool crib and in miscellaneous storage, six tenths in the first.
WITH stocked AS (
    SELECT p.productid,
           CASE WHEN p.productid % 12 = 0 THEN p.reorderpoint / 3 ELSE p.reorderpoint + 25 + (p.productid * 37) % 400 END AS total
    FROM production.product p
    WHERE EXISTS (SELECT 1 FROM purchasing.productvendor v WHERE v.productid = p.productid)
)
INSERT INTO production.productinventory (productid, locationid, shelf, bin, quantity, rowguid, modifieddate)
SELECT productid, 1, chr(65 + productid % 26), productid % 20, total * 6 / 10, md5(productid || '-1')::uuid, timestamp '2026-10-12'
FROM stocked
UNION ALL
SELECT productid, 6, chr(65 + (productid + 7) % 26), (productid + 3) % 20, total - total * 6 / 10, md5(productid || '-6')::uuid, timestamp '2026-10-12'
FROM stocked;
