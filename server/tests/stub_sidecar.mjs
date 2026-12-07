/**
 * Minimal cross-platform stub HTTP sidecar for supervisor integration tests.
 *
 * Args: <port> <state_file>
 * - Appends its PID to <state_file> on startup so tests can observe launches.
 * - Responds 200 OK on GET /health.
 * - Exits immediately with code 1 on POST /crash to simulate an unexpected crash.
 */
import http from "node:http";
import fs from "node:fs";

const port = Number(process.argv[2]);
const stateFile = process.argv[3];

if (!port || !stateFile) {
  console.error("Usage: node stub_sidecar.mjs <port> <state_file>");
  process.exit(2);
}

fs.appendFileSync(stateFile, `${process.pid}\n`, "utf8");

const server = http.createServer((req, res) => {
  if (req.method === "GET" && req.url === "/health") {
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ status: "ok", pid: process.pid }));
    return;
  }
  if (req.method === "POST" && req.url === "/crash") {
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ crashing: true }));
    setTimeout(() => process.exit(1), 20);
    return;
  }
  res.writeHead(404);
  res.end();
});

server.listen(port, "127.0.0.1");
