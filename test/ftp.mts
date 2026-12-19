// A small passive-mode FTP client whose connections take the vita tool's
// route, which runs through the Mac when this machine isn't on the Vita's
// network. `vita proxy` holds that route open and names it.
import { spawn } from "node:child_process";
import { once } from "node:events";
import net from "node:net";
import { VITA, splitLines } from "./device.mts";

export interface Route {
  route: string;
  host: string;
  ftp: number;
  socks: number | null;
  close(): void;
}

export async function openRoute(): Promise<Route> {
  const child = spawn(VITA, ["--no-autolaunch", "proxy"], { stdio: ["pipe", "pipe", "pipe"] });
  let out = "";
  let err = "";
  child.stdout.setEncoding("utf8");
  child.stderr.setEncoding("utf8").on("data", (d: string) => (err += d));
  const line = await new Promise<string>((resolve, reject) => {
    child.stdout.on("data", (d: string) => {
      out += d;
      if (out.includes("\n")) resolve(out.slice(0, out.indexOf("\n")));
    });
    child.on("error", reject);
    child.on("close", () => reject(new Error(`vita proxy ended: ${err.trim() || "no route"}`)));
  });
  return { ...JSON.parse(line), close: () => child.stdin.end() };
}

/** The bytes a socket sends, read as lines or counts, with a timeout. */
class Reader {
  private buf = Buffer.alloc(0);
  private ended: Error | null = null;
  private wake: (() => void) | null = null;
  private timeoutMs: number;

  constructor(sock: net.Socket, timeoutMs: number) {
    this.timeoutMs = timeoutMs;
    sock.on("data", (d: Buffer) => {
      this.buf = Buffer.concat([this.buf, d]);
      this.poke();
    });
    sock.on("error", e => {
      this.ended ??= e;
      this.poke();
    });
    sock.on("close", () => {
      this.ended ??= new Closed("the connection closed");
      this.poke();
    });
  }

  private poke() {
    const wake = this.wake;
    this.wake = null;
    wake?.();
  }

  private async more() {
    if (this.ended) throw this.ended;
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.wake = null;
        reject(new Error(`no answer in ${this.timeoutMs / 1000} s`));
      }, this.timeoutMs);
      this.wake = () => {
        clearTimeout(timer);
        resolve();
      };
    });
  }

  async exact(n: number) {
    while (this.buf.length < n) await this.more();
    const out = this.buf.subarray(0, n);
    this.buf = this.buf.subarray(n);
    return out;
  }

  async line() {
    let at: number;
    while ((at = this.buf.indexOf(10)) < 0) await this.more();
    const out = this.buf.subarray(0, at).toString("utf8").replace(/\r$/, "");
    this.buf = this.buf.subarray(at + 1);
    return out;
  }

  /** Everything until the other end closes. */
  async rest() {
    for (;;) {
      try {
        await this.more();
      } catch (e) {
        if (e instanceof Closed) return this.buf;
        throw e;
      }
    }
  }
}

class Closed extends Error {}

/** A reply the server sent with a 4xx or 5xx code, or another it shouldn't have. */
export class FtpError extends Error {}

/** A socket to host:port, through the Mac's SOCKS5 proxy when that's the
 * route, and the reader that has its first bytes. */
async function dial(route: Route, host: string, port: number, timeoutMs: number): Promise<[net.Socket, Reader]> {
  const viaMac = route.socks !== null && host === route.host;
  const sock = net.connect(viaMac ? { host: "127.0.0.1", port: route.socks! } : { host, port });
  const timer = setTimeout(() => sock.destroy(new Error(`can't reach ${host}:${port}`)), timeoutMs);
  try {
    await once(sock, "connect");
  } finally {
    clearTimeout(timer);
  }
  const r = new Reader(sock, timeoutMs);
  if (!viaMac) return [sock, r];
  try {
    sock.write(Buffer.from([5, 1, 0]));
    if (!(await r.exact(2)).equals(Buffer.from([5, 0]))) throw new Error("the SSH proxy through the Mac refused the connection");
    sock.write(Buffer.from([5, 1, 0, 1, ...host.split(".").map(Number), port >> 8, port & 255]));
    if ((await r.exact(10))[1] !== 0) throw new Error(`the Mac could not connect to ${host}:${port}`);
  } catch (e) {
    sock.destroy();
    throw e;
  }
  return [sock, r];
}

export class Ftp {
  private route: Route;
  private host: string;
  private sock: net.Socket;
  private r: Reader;
  private timeoutMs: number;

  private constructor(route: Route, host: string, [sock, r]: [net.Socket, Reader], timeoutMs: number) {
    this.route = route;
    this.host = host;
    this.sock = sock;
    this.r = r;
    this.timeoutMs = timeoutMs;
  }

  static async open(route: Route, host: string, port: number, timeoutSeconds: number) {
    const conn = await dial(route, host, port, timeoutSeconds * 1000);
    const ftp = new Ftp(route, host, conn, timeoutSeconds * 1000);
    try {
      await ftp.expect2(await ftp.reply());
    } catch (e) {
      ftp.close();
      throw e;
    }
    return ftp;
  }

  private async reply() {
    let text = await this.r.line();
    if (text[3] === "-") {
      const code = text.slice(0, 3);
      for (;;) {
        const next = await this.r.line();
        text += "\n" + next;
        if (next.startsWith(code + " ")) break;
      }
    }
    if (text[0] === "4" || text[0] === "5") throw new FtpError(text);
    return text;
  }

  private async expect2(text: string) {
    if (text[0] !== "2") throw new FtpError(text);
    return text;
  }

  async send(line: string) {
    this.sock.write(line + "\r\n");
    return this.reply();
  }

  async void(line: string) {
    return this.expect2(await this.send(line));
  }

  async login(user: string, password: string) {
    let reply = await this.send(`USER ${user}`);
    if (reply[0] === "3") reply = await this.send(`PASS ${password}`);
    await this.expect2(reply);
  }

  async pwd() {
    const reply = await this.void("PWD");
    const m = /"((?:[^"]|"")*)"/.exec(reply);
    return m ? m[1].replaceAll('""', '"') : "";
  }

  cwd(path: string) {
    return this.void(`CWD ${path}`);
  }

  async size(name: string) {
    const reply = await this.send(`SIZE ${name}`);
    return reply.startsWith("213") ? Number(reply.slice(4).trim()) : null;
  }

  private async transfer(command: string, type: "A" | "I", upload?: Buffer) {
    await this.void(`TYPE ${type}`);
    const pasv = await this.send("PASV");
    const m = /(\d+),(\d+),(\d+),(\d+),(\d+),(\d+)/.exec(pasv);
    if (!pasv.startsWith("227") || !m) throw new FtpError(pasv);
    // The address in the reply is the server's own idea of itself; the data
    // connection goes where the control connection went.
    const [data, dr] = await dial(this.route, this.host, Number(m[5]) * 256 + Number(m[6]), this.timeoutMs);
    try {
      let reply = await this.send(command);
      if (reply[0] === "2") reply = await this.reply();
      if (reply[0] !== "1") throw new FtpError(reply);
      let got = Buffer.alloc(0);
      if (upload) {
        data.end(upload);
        await once(data, "finish");
      } else got = await dr.rest();
      await this.expect2(await this.reply());
      return got;
    } finally {
      data.destroy();
    }
  }

  async lines(command: string) {
    return splitLines((await this.transfer(command, "A")).toString("utf8"));
  }

  nlst() {
    return this.lines("NLST");
  }

  retr(name: string) {
    return this.transfer(`RETR ${name}`, "I");
  }

  async stor(path: string, data: Buffer) {
    await this.transfer(`STOR ${path}`, "I", data);
  }

  /** Sends half of `data` and drops both connections, as a lost link would. */
  async dropUpload(path: string, data: Buffer) {
    await this.void("TYPE I");
    const m = /(\d+),(\d+),(\d+),(\d+),(\d+),(\d+)/.exec(await this.send("PASV"));
    if (!m) throw new FtpError("no PASV address");
    const [sock] = await dial(this.route, this.host, Number(m[5]) * 256 + Number(m[6]), this.timeoutMs);
    await this.send(`STOR ${path}`);
    await new Promise<void>(done => sock.write(data.subarray(0, data.length >> 1), () => done()));
    sock.destroy();
    this.close();
  }

  mkd(path: string) {
    return this.void(`MKD ${path}`);
  }

  dele(path: string) {
    return this.void(`DELE ${path}`);
  }

  rmd(path: string) {
    return this.void(`RMD ${path}`);
  }

  /** Says QUIT before closing. VitaCompanion keeps a session that just
   * drops, and enough of those stop its server answering at all. */
  async quit() {
    try {
      await this.void("QUIT");
    } finally {
      this.close();
    }
  }

  close() {
    this.sock.destroy();
  }
}

/** A path on VitaCompanion's server, which starts at the root. */
export const remote = (path: string) => (path.trim().startsWith("/") ? path.trim() : "/" + path.trim());

/** VitaCompanion's own server, for many files in one session, with a timeout
 * so a reply that never comes fails instead of hanging. */
export async function companion(route: Route) {
  const ftp = await Ftp.open(route, route.host, route.ftp, 20);
  await ftp.login("anonymous", "anonymous");
  return ftp;
}
