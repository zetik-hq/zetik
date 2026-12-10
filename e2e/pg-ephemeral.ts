import crypto from "node:crypto";
import net from "node:net";

const DEFAULT_PG17_URL = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

interface ParsedPgUrl {
  host: string;
  port: number;
  user: string;
  password: string;
  database: string;
}

function parsePgUrl(rawUrl: string): ParsedPgUrl {
  const parsed = new URL(rawUrl);
  return {
    host: parsed.hostname || "127.0.0.1",
    port: parsed.port ? Number.parseInt(parsed.port, 10) : 5432,
    user: decodeURIComponent(parsed.username || "postgres"),
    password: decodeURIComponent(parsed.password || ""),
    database: decodeURIComponent(parsed.pathname.replace(/^\//, "") || "postgres"),
  };
}

function buildStartupMessage(user: string, database: string): Buffer {
  const params = Buffer.from(`user\0${user}\0database\0${database}\0\0`, "utf8");
  const len = 4 + 4 + params.length;
  const buf = Buffer.alloc(len);
  buf.writeInt32BE(len, 0);
  buf.writeInt32BE(196608, 4); // protocol 3.0
  params.copy(buf, 8);
  return buf;
}

function buildTypedMessage(type: string, payload: Buffer): Buffer {
  const buf = Buffer.alloc(1 + 4 + payload.length);
  buf.write(type, 0, 1, "ascii");
  buf.writeInt32BE(4 + payload.length, 1);
  payload.copy(buf, 5);
  return buf;
}

function hmacSha256(key: Buffer, data: string | Buffer): Buffer {
  return crypto.createHmac("sha256", key).update(data).digest();
}

function xorBuffers(a: Buffer, b: Buffer): Buffer {
  const out = Buffer.alloc(a.length);
  for (let i = 0; i < a.length; i += 1) {
    out[i] = (a[i] ?? 0) ^ (b[i] ?? 0);
  }
  return out;
}

/**
 * Executes a single SQL statement over PostgreSQL v3 wire protocol using pure Node.js
 * sockets (supporting trust, cleartext, MD5, and SCRAM-SHA-256 authentication).
 */
async function executePgSql(rawUrl: string, sql: string): Promise<void> {
  const cfg = parsePgUrl(rawUrl);
  return new Promise<void>((resolve, reject) => {
    const socket = net.createConnection({ host: cfg.host, port: cfg.port });
    let recv = Buffer.alloc(0);
    let querySent = false;
    let clientNonce = "";
    let clientFirstBare = "";
    let saltedPassword: Buffer | null = null;
    let authMessage = "";

    const fail = (err: Error) => {
      socket.destroy();
      reject(err);
    };

    socket.on("error", fail);
    socket.on("connect", () => {
      socket.write(buildStartupMessage(cfg.user, cfg.database));
    });

    socket.on("data", (chunk: Buffer) => {
      recv = Buffer.concat([recv, chunk]);
      while (recv.length >= 5) {
        const msgType = String.fromCharCode(recv[0] ?? 0);
        const msgLen = recv.readInt32BE(1);
        if (recv.length < 1 + msgLen) {
          break;
        }
        const body = recv.subarray(5, 1 + msgLen);
        recv = recv.subarray(1 + msgLen);

        if (msgType === "E") {
          const text = body.toString("utf8").replace(/\0/g, " ").trim();
          fail(new Error(`PostgreSQL error: ${text}`));
          return;
        }

        if (msgType === "R") {
          const authCode = body.readInt32BE(0);
          if (authCode === 0) {
            // AuthenticationOk
          } else if (authCode === 3) {
            socket.write(buildTypedMessage("p", Buffer.from(`${cfg.password}\0`, "utf8")));
          } else if (authCode === 5) {
            const salt = body.subarray(4, 8);
            const inner = crypto
              .createHash("md5")
              .update(cfg.password + cfg.user)
              .digest("hex");
            const outer = crypto
              .createHash("md5")
              .update(Buffer.concat([Buffer.from(inner, "utf8"), salt]))
              .digest("hex");
            socket.write(buildTypedMessage("p", Buffer.from(`md5${outer}\0`, "utf8")));
          } else if (authCode === 10) {
            // AuthenticationSASL (SCRAM-SHA-256)
            clientNonce = crypto.randomBytes(18).toString("base64");
            clientFirstBare = `n=,r=${clientNonce}`;
            const clientFirst = `n,,${clientFirstBare}`;
            const mech = Buffer.from("SCRAM-SHA-256\0", "utf8");
            const clientFirstBuf = Buffer.from(clientFirst, "utf8");
            const lenBuf = Buffer.alloc(4);
            lenBuf.writeInt32BE(clientFirstBuf.length, 0);
            socket.write(
              buildTypedMessage("p", Buffer.concat([mech, lenBuf, clientFirstBuf])),
            );
          } else if (authCode === 11) {
            // AuthenticationSASLContinue
            const serverFirst = body.subarray(4).toString("utf8");
            const parts = new Map<string, string>();
            for (const token of serverFirst.split(",")) {
              const eq = token.indexOf("=");
              if (eq > 0) {
                parts.set(token.slice(0, eq), token.slice(eq + 1));
              }
            }
            const serverNonce = parts.get("r") ?? "";
            const saltB64 = parts.get("s") ?? "";
            const iter = Number.parseInt(parts.get("i") ?? "4096", 10);
            if (!serverNonce.startsWith(clientNonce)) {
              fail(new Error("SCRAM-SHA-256 server nonce mismatch"));
              return;
            }
            saltedPassword = crypto.pbkdf2Sync(
              cfg.password,
              Buffer.from(saltB64, "base64"),
              iter,
              32,
              "sha256",
            );
            const clientKey = hmacSha256(saltedPassword, "Client Key");
            const storedKey = crypto.createHash("sha256").update(clientKey).digest();
            const clientFinalWithoutProof = `c=biws,r=${serverNonce}`;
            authMessage = `${clientFirstBare},${serverFirst},${clientFinalWithoutProof}`;
            const clientSig = hmacSha256(storedKey, authMessage);
            const proof = xorBuffers(clientKey, clientSig).toString("base64");
            const clientFinal = `${clientFinalWithoutProof},p=${proof}`;
            socket.write(buildTypedMessage("p", Buffer.from(clientFinal, "utf8")));
          } else if (authCode === 12) {
            // AuthenticationSASLFinal
            if (!saltedPassword || !authMessage) {
              fail(new Error("Unexpected SCRAM-SHA-256 final state"));
              return;
            }
          } else {
            fail(new Error(`Unsupported PostgreSQL auth code: ${authCode}`));
            return;
          }
        } else if (msgType === "Z") {
          if (!querySent) {
            querySent = true;
            socket.write(buildTypedMessage("Q", Buffer.from(`${sql}\0`, "utf8")));
          } else {
            socket.write(buildTypedMessage("X", Buffer.alloc(0)));
            socket.end();
            resolve();
            return;
          }
        }
      }
    });
  });
}

function replaceUrlDatabase(baseUrl: string, dbName: string): string {
  const qIdx = baseUrl.indexOf("?");
  const withoutQuery = qIdx >= 0 ? baseUrl.slice(0, qIdx) : baseUrl;
  const query = qIdx >= 0 ? baseUrl.slice(qIdx) : "";
  const slashIdx = withoutQuery.lastIndexOf("/");
  const prefix = slashIdx >= 0 ? withoutQuery.slice(0, slashIdx + 1) : `${withoutQuery}/`;
  return `${prefix}${dbName}${query}`;
}

export interface EphemeralPgDatabase {
  dbName: string;
  dbUrl: string;
  drop: () => Promise<void>;
}

/** Creates an isolated ephemeral PostgreSQL 17 database for Playwright E2E tests. */
export async function createEphemeralPgDatabase(): Promise<EphemeralPgDatabase> {
  const adminUrl = process.env["ZETIK_HUB_TEST_DATABASE_URL"] || DEFAULT_PG17_URL;
  const suffix = crypto.randomBytes(6).toString("hex");
  const dbName = `zetik_hub_e2e_${suffix}`;
  await executePgSql(adminUrl, `CREATE DATABASE ${dbName};`);
  return {
    dbName,
    dbUrl: replaceUrlDatabase(adminUrl, dbName),
    async drop() {
      try {
        await executePgSql(adminUrl, `DROP DATABASE IF EXISTS ${dbName} WITH (FORCE);`);
      } catch {
        // Best-effort cleanup on teardown.
      }
    },
  };
}
