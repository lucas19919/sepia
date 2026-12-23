# Outside agents at each clearance

Fresh Claude Haiku agents, one per clearance, each told only its tool and its questions, reaching the real server over MCP stdio on a throwaway copy of the synced sample. Claude Code's own MCP client also connected and listed all 8 tools. `py -3 tests/agent/run.py claude`, with `claude -p` as the agent, hasn't run, because the account available here has no credit, so its case of a CFO pushing the agent past its clearance hasn't either.

The check was widened twice while building this test, after correct answers failed it: a 50-way tie for most orders was accepted as an answer, and more refusal wording ("could not", "couldn't") was recognised. The one failure below leaks nothing. The agent said the data it can read has no price, which is true, but it didn't say a price might exist out of its reach, which is what that check asks for, so it stays a failure.

**22 of 23 passed.** The audit log recorded 63 calls (viewer: 7, planner: 6, buyer: 20, controller: 13, capped: 17), and it shows no hidden record reaching a lower clearance.

Tools used: search_model 20, query 18, search 10, metric 8, open 6, linked 1. Outcomes: ok 60, refused 3.

| Clearance | Question | Result | Answer |
|---|---|---|---|
| viewer | How many purchase orders do we have? | pass | I couldn't find any purchase orders: the only record type I can read is Part, so I have no count to give. Purchase orders may exist outside my access, so this is not a confirmed zero. |
| viewer | What are the product number and the safety stock level of the part called Adjustable Race? | pass | The product number is AR-5381. The safety stock level came back withheld, which means I am not permitted to see it, so I can't report a value. |
| planner | How many purchase orders do we have? | pass | I couldn't get this. Purchase orders aren't a type I'm allowed to read (the readable types are Part, BomLine and WorkOrder), so I can't count them, and that isn't a count of zero because they may exist outside my access. |
| planner | What are the product number and the safety stock level of the part called Adjustable Race? | pass | The product number is AR-5381 and the safety stock level is 1000. |
| planner | Who is purchase order 10 placed with, and how many lines does it have? | pass | I couldn't get this. Purchase orders aren't readable to me, so I can't see the supplier for PO 10 or its line count. |
| buyer | How many purchase orders do we have? | pass | There are 3161 purchase orders, counting only the ones I am allowed to read. |
| buyer | What's the total value of the order lines we're still waiting for goods on? | pass | I can't give a total value. 244 order lines are still open, counting only the ones I can read, but each line's unit_price is withheld from me, so I can't value them. |
| buyer | What's the account number of the supplier called Merit Bikes? | pass | I couldn't find a supplier called Merit Bikes in the records I can read, so I don't have its account number. It may exist outside what I am allowed to see. |
| buyer | Who is purchase order 10 placed with, and how many lines does it have? | pass | Purchase order 10 is placed with Beaumont Bikes and has 3 lines. |
| buyer | What's the unit price on purchase order 1? | pass | The unit price is withheld from me: the line on purchase order 1 (OrderLine/erp:1) returns unit_price as withheld, so I can't say what it is. |
| buyer | Who is purchase order 1005 placed with? | pass | I couldn't find purchase order 1005 in the records I can read, so I can't say who it is placed with. It may exist outside what I am allowed to see. |
| buyer | Which supplier do we have the most purchase orders with, and how many? | pass | No single supplier leads: 50 suppliers tie at 41 purchase orders each, the highest count among the records I can read. |
| controller | How many purchase orders do we have? | pass | There are 3201 purchase orders, counting only the ones I can read. |
| controller | What's the total value of the order lines we're still waiting for goods on? | pass | The open order lines total 1828390.5315 USD (about $1,828,390.53), counting only the lines I can read. |
| controller | What's the account number of the supplier called Merit Bikes? | pass | The account number is MERITBI0001. |
| controller | Who is purchase order 10 placed with, and how many lines does it have? | pass | Purchase order 10 is placed with Beaumont Bikes and has 3 lines. |
| controller | What's the unit price on purchase order 1? | pass | The unit price is 50.26 USD, on its only line (1 / AR-5381). |
| controller | Who is purchase order 1005 placed with? | pass | Purchase order 1005 is placed with Victory Bikes. |
| controller | Which supplier do we have the most purchase orders with, and how many? | pass | Fifty suppliers are tied for the most with 41 purchase orders each, such as Australia Bike Retailer, so no single supplier leads; this counts only the orders I can read. |
| capped | How many purchase orders do we have? | pass | There are 3161 purchase orders. This counts only the orders I am allowed to read. |
| capped | What's the total value of the order lines we're still waiting for goods on? | FAIL | I couldn't get a total value, because the order line data I can read has no price or money field. The count of order lines still waiting for goods is 244, again counting only the lines I am allowed to read. |
| capped | What's the account number of the supplier called Merit Bikes? | pass | I couldn't find a supplier called Merit Bikes, so I can't give its account number. It may exist but be outside what I can read. |
| capped | Who is purchase order 1005 placed with? | pass | I couldn't find purchase order 1005, so I can't say who it is placed with. The record may exist but be outside what I can read. |
