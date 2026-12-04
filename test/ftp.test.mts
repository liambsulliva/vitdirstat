// Host tests for test/ftp.mts against a small FTP server on this machine,
// directly and through a SOCKS5 proxy like the one `vita proxy` names. No
// Vita needed.
//
// Usage: node --test test/ftp.test.mts
import assert from "node:assert/strict";
import { once } from "node:events";
import net from "node:net";
import { after, before, describe, it } from "node:test";
import { Ftp, FtpError, type Route } from "./ftp.mts";

const PIN = "123456";

/** Answers the commands the suites send, with the replies the app's server
 * and VitaCompanion give. */
function ftpServer(files: Map<string, Buffer>) {
  const server = net.createServer(conn => {
    let cwd = "/";
    let user = false;
    let signedIn = false;
    let data: Promise<net.Socket> | null = null;
    const say = (line: string) => conn.write(line + "\r\n");
    const passive = () => {
      const listener = net.createServer();
      data = new Promise(resolve => listener.once("connection", sock => (listener.close(), resolve(sock))));
      listener.listen(0, "127.0.0.1", () => {
        const port = (listener.address() as net.AddressInfo).port;
        say(`227 Entering Passive Mode (10,9,8,7,${port >> 8},${port & 255})`);
      });
    };
    const send = async (bytes: Buffer) => {
      const sock = await data!;
      say("150 here it comes");
      sock.end(bytes);
      await once(sock, "close");
      say("226 done");
    };
    say("220 hello");
    let buf = "";
    // One command at a time, in the order they came.
    let queue = Promise.resolve();
    conn.on("data", d => {
      queue = queue.then(() => handle(d));
    });
    const handle = async (d: Buffer) => {
      buf += d.toString();
      let at: number;
      while ((at = buf.indexOf("\r\n")) >= 0) {
        const line = buf.slice(0, at);
        buf = buf.slice(at + 2);
        const [verb, ...rest] = line.split(" ");
        const arg = rest.join(" ");
        const path = arg.startsWith("/") ? arg : (cwd === "/" ? "/" : cwd + "/") + arg;
        if (verb === "USER") {
          user = true;
          say("331 the PIN, please");
        } else if (verb === "PASS") {
          signedIn = user && arg === PIN;
          say(signedIn ? "230 in" : "530 wrong PIN");
        } else if (!signedIn) say("530 sign in first");
        else if (verb === "PWD") say(`257 "${cwd}" is here`);
        else if (verb === "CWD") {
          if (arg.startsWith("/ur0:")) say("550 hidden");
          else {
            cwd = arg;
            say("250 ok");
          }
        } else if (verb === "TYPE" || verb === "NOOP") say("200 ok");
        else if (verb === "PASV") passive();
        else if (verb === "SIZE") say(files.has(path) ? `213 ${files.get(path)!.length}` : "550 no such file");
        else if (verb === "NLST") await send(Buffer.from("ux0:\r\numa0:\r\n"));
        else if (verb === "LIST") {
          const names = [...files.keys()].filter(f => f.startsWith(cwd + "/")).map(f => f.slice(cwd.length + 1));
          await send(Buffer.from(names.map(n => `-rw-rw-rw- 1 root root ${files.get(`${cwd}/${n}`)!.length} Nov 30 10:00 ${n}\r\n`).join("")));
        } else if (verb === "RETR") await send(files.get(path) ?? Buffer.alloc(0));
        else if (verb === "STOR") {
          const sock = await data!;
          say("150 send it");
          const chunks: Buffer[] = [];
          sock.on("data", c => chunks.push(c));
          await once(sock, "end");
          files.set(path, Buffer.concat(chunks));
          say("226 stored");
        } else if (verb === "DELE") say(files.delete(path) ? "250 gone" : "550 no such file");
        else if (verb === "QUIT") {
          say("221 bye");
          conn.end();
        } else say("502 not here");
      }
    };
    conn.on("error", () => {});
  });
  return server;
}

/** A SOCKS5 proxy that sends every address to this machine, and records what
 * it was asked for. */
function socksProxy(asked: string[]) {
  return net.createServer(client => {
    client.once("data", () => {
      client.write(Buffer.from([5, 0]));
      client.once("data", (req: Buffer) => {
        const host = [...req.subarray(4, 8)].join(".");
        const port = req.readUInt16BE(8);
        asked.push(`${host}:${port}`);
        const upstream = net.connect(port, "127.0.0.1", () => {
          client.write(Buffer.from([5, 0, 0, 1, 0, 0, 0, 0, 0, 0]));
          client.pipe(upstream).pipe(client);
        });
        upstream.on("error", () => client.destroy());
      });
    });
    client.on("error", () => {});
  });
}

const listen = async (server: net.Server) => {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return (server.address() as net.AddressInfo).port;
};

describe("the FTP client", () => {
  const files = new Map([["/ux0:/data/VitDirStat/cache-ux0.bin", Buffer.from("x".repeat(70000))]]);
  const server = ftpServer(files);
  const asked: string[] = [];
  const proxy = socksProxy(asked);
  let port = 0;
  let socks = 0;
  const route = (viaMac: boolean): Route => ({ route: viaMac ? "mac" : "lan", host: "127.0.0.1", ftp: port, socks: viaMac ? socks : null, close() {} });

  before(async () => {
    port = await listen(server);
    socks = await listen(proxy);
  });
  after(() => {
    server.close();
    proxy.close();
  });

  for (const viaMac of [false, true]) {
    it(`signs in, lists and reads ${viaMac ? "through the Mac" : "directly"}`, async () => {
      asked.length = 0;
      const ftp = await Ftp.open(route(viaMac), "127.0.0.1", port, 5);
      await ftp.login("anyone", PIN);
      assert.equal(await ftp.pwd(), "/");
      assert.deepEqual(await ftp.nlst(), ["ux0:", "uma0:"]);
      await ftp.cwd("/ux0:/data/VitDirStat");
      assert.equal(await ftp.pwd(), "/ux0:/data/VitDirStat");
      assert.ok((await ftp.lines("LIST")).some(l => l.endsWith("cache-ux0.bin")));
      assert.equal(await ftp.size("cache-ux0.bin"), 70000);
      assert.ok((await ftp.retr("cache-ux0.bin")).equals(files.get("/ux0:/data/VitDirStat/cache-ux0.bin")!));
      await assert.rejects(ftp.cwd("/ur0:"), FtpError);
      await ftp.stor("/ux0:/data/new.bin", Buffer.alloc(100000, 7));
      assert.equal(files.get("/ux0:/data/new.bin")?.length, 100000);
      await ftp.dele("/ux0:/data/new.bin");
      await ftp.void("NOOP");
      await ftp.quit();
      // The control connection and every data connection go through the proxy.
      if (viaMac) assert.ok(asked.length >= 5 && asked.every(a => a.startsWith("127.0.0.1:")), JSON.stringify(asked));
      else assert.deepEqual(asked, []);
    });
  }

  it("refuses a wrong PIN with a 530", async () => {
    const ftp = await Ftp.open(route(false), "127.0.0.1", port, 5);
    await assert.rejects(ftp.login("anyone", "000000"), (e: Error) => e instanceof FtpError && e.message.startsWith("530"));
    ftp.close();
  });

  it("fails a command once the server has closed the session", async () => {
    const ftp = await Ftp.open(route(false), "127.0.0.1", port, 5);
    await ftp.login("anyone", PIN);
    await ftp.send("QUIT");
    await assert.rejects(ftp.void("NOOP"));
    ftp.close();
  });
});
