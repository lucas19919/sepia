-- Whose each connection to Sepia is, and which tool is at the other end (product.md, P45, PR 135), so Build's External
-- tools can list twenty of them by person and by tool. A BI connection's tool is picked as it's made, and its person is
-- whoever answers for it, which is its maker until someone else is named. An AI token's client is the name the program
-- gave when it connected over MCP, such as "claude-code", and empty until it has. Only added.
ALTER TABLE sepia.service_accounts ADD COLUMN IF NOT EXISTS tool text;
ALTER TABLE sepia.service_accounts ADD COLUMN IF NOT EXISTS belongs_to text;
ALTER TABLE sepia.ai_tokens ADD COLUMN IF NOT EXISTS client text;
