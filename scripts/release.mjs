// Compila Rust’n’Roll y publica el .exe en GitHub, de donde lo baja el actualizador.
// Uso: pnpm release "Qué cambió en esta versión"
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";

const REPO = "stkabir/rust-n-roll";
const root = join(import.meta.dirname, "..");
// El actualizador busca este nombre exacto; ver ASSET en src/update.rs.
const exe = join(root, "target/release/rust-n-roll.exe");

function fail(message) {
  console.error(`\n${message}`);
  process.exit(1);
}

function git(...args) {
  try {
    return execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
  } catch {
    fail(`Falló: git ${args.join(" ")}`);
  }
}

const notes = process.argv.slice(2).join(" ").trim();
if (!notes) fail('Indica las novedades: pnpm release "Qué cambió en esta versión"');

// Cargo.toml es el único lugar donde se cambia la versión.
const manifest = readFileSync(join(root, "Cargo.toml"), "utf8");
const version = manifest.match(/^version = "(.+)"/m)?.[1];
if (!version) fail("No se encontró la versión en Cargo.toml.");
const tag = `v${version}`;

// El cambio de versión no necesita commit previo: lo hace este script.
const withoutVersion = (text) => text.replaceAll("\r\n", "\n").replace(/^version = ".+"/m, "").trim();
if (
  git("status", "--porcelain", "--", ".", ":!Cargo.toml", ":!Cargo.lock") ||
  withoutVersion(manifest) !== withoutVersion(git("show", "HEAD:Cargo.toml"))
) {
  fail("Hay cambios sin confirmar, aparte de la versión. Haz el commit antes de publicar.");
}

git("fetch", "origin", "main", "--tags");
if (git("rev-parse", "HEAD") !== git("rev-parse", "origin/main")) {
  fail("Tu commit no es el último de origin/main. Sincroniza main (git pull / git push) antes de publicar.");
}
if (git("tag", "--list", tag)) fail(`La etiqueta ${tag} ya existe. Sube la versión en Cargo.toml.`);
if (spawnSync("gh", ["auth", "status"], { stdio: "ignore" }).status !== 0) {
  fail("GitHub CLI no está listo. Ejecuta: gh auth login");
}

// Veeet se compila desde la carpeta hermana, con todo y cambios sin confirmar.
const veeet = spawnSync("git", ["-C", join(root, "../music-player"), "status", "--porcelain"], { encoding: "utf8" });
if (veeet.stdout?.trim()) console.warn("Aviso: ../music-player tiene cambios sin confirmar y entrarán en el .exe.\n");

// La carpeta de rustup no está en el PATH de todas las terminales. Windows escribe "Path".
const pathKey = Object.keys(process.env).find((key) => key.toUpperCase() === "PATH") ?? "PATH";
const buildPath = `${join(homedir(), ".cargo", "bin")}${delimiter}${process.env[pathKey] ?? ""}`;
const cargo = (...args) =>
  spawnSync("cargo", args, { cwd: root, stdio: "inherit", env: { ...process.env, [pathKey]: buildPath } }).status === 0;

// Copia la versión a Cargo.lock sin tocar las demás dependencias.
if (!cargo("update", "--workspace", "--offline")) fail("No se pudo actualizar Cargo.lock. No se publicó nada.");

if (!cargo("build", "--release", "--locked", "--target-dir", join(root, "target"))) {
  fail("La compilación falló. No se publicó nada.");
}
if (!existsSync(exe)) fail(`No se encontró ${exe}. No se publicó nada.`);

// GitHub crea la etiqueta sobre este commit, así que ya debe estar allá.
if (git("status", "--porcelain")) {
  git("commit", "--message", tag, "--", "Cargo.toml", "Cargo.lock");
  git("push", "origin", "HEAD:main");
}
const commit = git("rev-parse", "HEAD");

try {
  execFileSync(
    "gh",
    [
      "release", "create", tag, exe,
      "--repo", REPO,
      "--target", commit,
      "--title", tag,
      "--notes", notes,
      "--latest",
    ],
    { cwd: root, stdio: "inherit" },
  );
} catch {
  fail("No se pudo crear el release. Revisa el mensaje de arriba.");
}

// La etiqueta la creó GitHub; se baja para tenerla también aquí.
spawnSync("git", ["fetch", "origin", "--tags"], { cwd: root, stdio: "ignore" });

console.log(`\nPublicado: https://github.com/${REPO}/releases/tag/${tag}`);
