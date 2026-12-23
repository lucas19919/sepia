-- Part of Microsoft's AdventureWorks sample database, in the Postgres port at
-- github.com/lorint/AdventureWorks-for-Postgres. Columns and types only.
-- "Name" and "AccountNumber" are text types, and "Flag" and "NameStyle" are booleans.

CREATE TABLE Purchasing.Vendor (
  BusinessEntityID INT NOT NULL,
  AccountNumber "AccountNumber" NOT NULL,
  Name "Name" NOT NULL,
  CreditRating smallint NOT NULL,
  PreferredVendorStatus "Flag" NOT NULL,
  ActiveFlag "Flag" NOT NULL,
  PurchasingWebServiceURL varchar(1024),
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Purchasing.ProductVendor (
  ProductID INT NOT NULL,
  BusinessEntityID INT NOT NULL,
  AverageLeadTime INT NOT NULL,
  StandardPrice numeric NOT NULL,
  LastReceiptCost numeric,
  LastReceiptDate TIMESTAMP,
  MinOrderQty INT NOT NULL,
  MaxOrderQty INT NOT NULL,
  OnOrderQty INT,
  UnitMeasureCode char(3) NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Purchasing.PurchaseOrderHeader (
  PurchaseOrderID SERIAL NOT NULL,
  RevisionNumber smallint NOT NULL,
  Status smallint NOT NULL,
  EmployeeID INT NOT NULL,
  VendorID INT NOT NULL,
  ShipMethodID INT NOT NULL,
  OrderDate TIMESTAMP NOT NULL,
  ShipDate TIMESTAMP,
  SubTotal numeric NOT NULL,
  TaxAmt numeric NOT NULL,
  Freight numeric NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Purchasing.PurchaseOrderDetail (
  PurchaseOrderID INT NOT NULL,
  PurchaseOrderDetailID SERIAL NOT NULL,
  DueDate TIMESTAMP NOT NULL,
  OrderQty smallint NOT NULL,
  ProductID INT NOT NULL,
  UnitPrice numeric NOT NULL,
  ReceivedQty decimal(8, 2) NOT NULL,
  RejectedQty decimal(8, 2) NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Purchasing.ShipMethod (
  ShipMethodID SERIAL NOT NULL,
  Name "Name" NOT NULL,
  ShipBase numeric NOT NULL,
  ShipRate numeric NOT NULL,
  rowguid uuid NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Production.Product (
  ProductID SERIAL NOT NULL,
  Name "Name" NOT NULL,
  ProductNumber varchar(25) NOT NULL,
  MakeFlag "Flag" NOT NULL,
  FinishedGoodsFlag "Flag" NOT NULL,
  Color varchar(15),
  SafetyStockLevel smallint NOT NULL,
  ReorderPoint smallint NOT NULL,
  StandardCost numeric NOT NULL,
  ListPrice numeric NOT NULL,
  Size varchar(5),
  SizeUnitMeasureCode char(3),
  WeightUnitMeasureCode char(3),
  Weight decimal(8, 2),
  DaysToManufacture INT NOT NULL,
  ProductLine char(2),
  Class char(2),
  Style char(2),
  ProductSubcategoryID INT,
  ProductModelID INT,
  SellStartDate TIMESTAMP NOT NULL,
  SellEndDate TIMESTAMP,
  DiscontinuedDate TIMESTAMP,
  rowguid uuid NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Production.ProductInventory (
  ProductID INT NOT NULL,
  LocationID smallint NOT NULL,
  Shelf varchar(10) NOT NULL,
  Bin smallint NOT NULL,
  Quantity smallint NOT NULL,
  rowguid uuid NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Production.WorkOrder (
  WorkOrderID SERIAL NOT NULL,
  ProductID INT NOT NULL,
  OrderQty INT NOT NULL,
  ScrappedQty smallint NOT NULL,
  StartDate TIMESTAMP NOT NULL,
  EndDate TIMESTAMP,
  DueDate TIMESTAMP NOT NULL,
  ScrapReasonID smallint,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Production.BillOfMaterials (
  BillOfMaterialsID SERIAL NOT NULL,
  ProductAssemblyID INT,
  ComponentID INT NOT NULL,
  StartDate TIMESTAMP NOT NULL,
  EndDate TIMESTAMP,
  UnitMeasureCode char(3) NOT NULL,
  BOMLevel smallint NOT NULL,
  PerAssemblyQty decimal(8, 2) NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Person.Person (
  BusinessEntityID INT NOT NULL,
  PersonType char(2) NOT NULL,
  NameStyle "NameStyle" NOT NULL,
  Title varchar(8),
  FirstName "Name" NOT NULL,
  MiddleName "Name",
  LastName "Name" NOT NULL,
  Suffix varchar(10),
  EmailPromotion INT NOT NULL,
  AdditionalContactInfo XML,
  Demographics XML,
  rowguid uuid NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);

CREATE TABLE Person.BusinessEntityContact (
  BusinessEntityID INT NOT NULL,
  PersonID INT NOT NULL,
  ContactTypeID INT NOT NULL,
  rowguid uuid NOT NULL,
  ModifiedDate TIMESTAMP NOT NULL
);
