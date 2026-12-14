#!/usr/bin/env -S deno run -A

enum BuildType {
	Release = "release",
	Debug = "debug",
}

enum Architecture {
	Wasip3 = "wasm32-wasip3",
	Unknown = "wasm32-unknown-unknown",
}

function joinPath(...segments: string[]): string {
	const cleaned = segments.map((s, i) => {
		if (i === 0) return s.replace(/\/+$/, "");
		return s.replace(/^\/+|\/+$/g, "");
	}).filter((s) => s.length > 0);
	const joined = cleaned.join("/");
	return segments[0]?.startsWith("/") && !joined.startsWith("/")
		? `/${joined}`
		: joined;
}

function isAbsolutePath(path: string): boolean {
	return path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path);
}

class Wasm {
	name: string;
	crateDir: string;
	architecture: Architecture;
	buildType: BuildType;

	constructor(
		name: string,
		crateDir: string,
		architecture: Architecture = Architecture.Wasip3,
		buildType: BuildType = BuildType.Release,
	) {
		this.name = name;
		this.crateDir = crateDir;
		this.architecture = architecture;
		this.buildType = buildType;
	}

	get artifactRelPath(): string {
		return `${this.architecture}/${this.buildType}/${this.name}`;
	}

	resolveArtifactPath(compositionRoot: string, cargoTargetDir?: string): string {
		if (cargoTargetDir && cargoTargetDir.trim().length > 0) {
			const trimmed = cargoTargetDir.trim();
			const baseTargetDir = isAbsolutePath(trimmed)
				? trimmed
				: joinPath(Deno.cwd(), trimmed);
			return joinPath(baseTargetDir, this.artifactRelPath);
		}
		return joinPath(compositionRoot, this.crateDir, "target", this.artifactRelPath);
	}
}

async function runCommand(cmd: string, args: string[]): Promise<void> {
	const command = new Deno.Command(cmd, {
		args,
		stdout: "inherit",
		stderr: "inherit",
	});
	const child = command.spawn();
	const status = await child.status;
	if (!status.success) {
		throw new Error(`Command failed (${status.code}): ${cmd} ${args.join(" ")}`);
	}
}

class Context {
	projectRoot: string;
	compositionRoot: string;
	outputDir: string;
	cargoTargetDir?: string;
	wasm: Wasm;
	plugs: Array<Wasm>;

	constructor(
		wasm: Wasm,
		plugs: Array<Wasm> = [],
		projectRoot: string = new URL("../..", import.meta.url).pathname,
		compositionRoot: string = new URL("..", import.meta.url).pathname,
	) {
		this.wasm = wasm;
		this.plugs = plugs;
		this.projectRoot = projectRoot.replace(/\/+$/, "");
		this.compositionRoot = compositionRoot.replace(/\/+$/, "");
		this.outputDir = joinPath(this.projectRoot, "composed");
		this.cargoTargetDir = Deno.env.get("CARGO_TARGET_DIR");
	}

	async start(): Promise<void> {
		console.log(`Start composition: ${this.wasm.name}`);
		this.showConfig();
		await this.createOutputDir();
		await this.compose();
		await this.validate();
		console.log(`Done. Stored at ${this.outputFilePath}`);
	}

	private showConfig(): void {
		console.log(`Project root = ${this.projectRoot}`);
		console.log(`Composition root = ${this.compositionRoot}`);
		if (this.cargoTargetDir && this.cargoTargetDir.trim().length > 0) {
			console.log(`CARGO_TARGET_DIR = ${this.cargoTargetDir}`);
		}
		console.log(`Socket component = ${this.resolvePath(this.wasm)}`);
		for (const plug of this.plugs) {
			console.log(`Plug component = ${this.resolvePath(plug)}`);
		}
		console.log(`Composed Wasm file is stored as ${this.outputFilePath}`);
	}

	private resolvePath(wasm: Wasm): string {
		return wasm.resolveArtifactPath(this.compositionRoot, this.cargoTargetDir);
	}

	private async compose(): Promise<void> {
		const plugOptions = this.plugs.flatMap((plug) => [
			"--plug",
			this.resolvePath(plug),
		]);
		const args = [
			"plug",
			...plugOptions,
			"-o",
			this.outputFilePath,
			this.resolvePath(this.wasm),
		];
		await runCommand("wac", args);
	}

	private async validate(): Promise<void> {
		await runCommand("wasm-tools", [
			"validate",
			"--features",
			"all",
			this.outputFilePath,
		]);
	}

	private get outputFilePath(): string {
		return joinPath(this.outputDir, this.wasm.name);
	}

	private async createOutputDir(): Promise<void> {
		await Deno.mkdir(this.outputDir, { recursive: true });
	}
}

async function main(): Promise<void> {
	const host = new Wasm("calculation-cli.wasm", "cli");
	const plugs = [
		new Wasm("calculation_add.wasm", "add"),
		new Wasm("formatter_ferris.wasm", "formatter"),
		new Wasm("fraction_add.wasm", "fraction-add"),
		new Wasm("resource_handler.wasm", "resource-handler"),
	];
	const context = new Context(host, plugs);
	await context.start();
}

if (import.meta.main) {
	try {
		await main();
	} catch (err) {
		console.error(err instanceof Error ? err.message : String(err));
		Deno.exit(1);
	}
}
