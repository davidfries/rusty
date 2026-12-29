import { useState } from "react";
import { OrbitControls } from "@react-three/drei";
import { Canvas } from "@react-three/fiber";

type ShapeMode = "torus" | "box" | "sphere";

export function ScenePage() {
  const [accentColor, setAccentColor] = useState<string>("#38bdf8");
  const [spinSpeed, setSpinSpeed] = useState<number>(0.9);
  const [shape, setShape] = useState<ShapeMode>("torus");

  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-2xl font-bold text-white">3D Scene</h1>
          <p className="text-sm text-slate-400">
            Interactive React Three Fiber scene compiled to native wgpu.
          </p>
        </div>
        <div className="panel text-sm">
          <span className="text-slate-400">Accent: </span>
          <span style={{ color: accentColor, fontWeight: 700 }}>
            {accentColor}
          </span>
        </div>
      </div>

      <Canvas
        camera={{ position: [0, 1.8, 5.2], fov: 45 }}
        className="w-full h-[420px] rounded-xl border border-slate-700"
      >
        <color attach="background" args={["#0b1120"]} />
        <ambientLight intensity={0.35} />
        <directionalLight position={[5, 8, 5]} intensity={1.3} color="#ffffff" />
        <pointLight position={[-4, 3, 2]} intensity={0.9} color={accentColor} />
        <OrbitControls />
        <mesh position={[0, 0.3, 0]} spin={[0.4, spinSpeed, 0.15]}>
          <torusGeometry args={[1.05, 0.36, 20, 48]} />
          <meshStandardMaterial color={accentColor} roughness={0.25} metalness={0.65} />
        </mesh>
        <mesh position={[-2.1, 0.2, -0.4]} spin={[0.6, 0.8, 0.0]}>
          <boxGeometry args={[0.95, 0.95, 0.95]} />
          <meshStandardMaterial color="#f43f5e" roughness={0.35} metalness={0.4} />
        </mesh>
        <mesh position={[2.1, 0.3, -0.3]} spin={[0.0, 0.5, 0.0]}>
          <sphereGeometry args={[0.75, 28, 20]} />
          <meshStandardMaterial color="#34d399" roughness={0.2} metalness={0.75} />
        </mesh>
        <mesh position={[0, -1.35, 0]} rotation={[-1.5708, 0, 0]}>
          <planeGeometry args={[12, 12]} />
          <meshStandardMaterial color="#1e293b" roughness={0.85} metalness={0.1} />
        </mesh>
      </Canvas>

      <div className="panel flex flex-col gap-4">
        <div className="flex flex-col gap-2">
          <span className="text-sm font-semibold text-slate-300">Accent Color</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setAccentColor("#38bdf8")}
              className={
                accentColor === "#38bdf8"
                  ? "px-3 py-2 rounded-lg bg-sky-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Cyan
            </button>
            <button
              type="button"
              onClick={() => setAccentColor("#a855f7")}
              className={
                accentColor === "#a855f7"
                  ? "px-3 py-2 rounded-lg bg-purple-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Violet
            </button>
            <button
              type="button"
              onClick={() => setAccentColor("#10b981")}
              className={
                accentColor === "#10b981"
                  ? "px-3 py-2 rounded-lg bg-emerald-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Emerald
            </button>
            <button
              type="button"
              onClick={() => setAccentColor("#f59e0b")}
              className={
                accentColor === "#f59e0b"
                  ? "px-3 py-2 rounded-lg bg-amber-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Amber
            </button>
          </div>
        </div>

        <div className="flex flex-col gap-2">
          <span className="text-sm font-semibold text-slate-300">Spin Speed</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setSpinSpeed(0)}
              className={
                spinSpeed === 0
                  ? "px-3 py-2 rounded-lg bg-sky-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Pause
            </button>
            <button
              type="button"
              onClick={() => setSpinSpeed(0.9)}
              className={
                spinSpeed === 0.9
                  ? "px-3 py-2 rounded-lg bg-sky-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Normal
            </button>
            <button
              type="button"
              onClick={() => setSpinSpeed(2.4)}
              className={
                spinSpeed === 2.4
                  ? "px-3 py-2 rounded-lg bg-sky-500 text-white text-sm font-medium"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Fast
            </button>
          </div>
        </div>

        <div className="flex flex-col gap-2">
          <span className="text-sm font-semibold text-slate-300">Inspect Mesh</span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setShape("torus")}
              className={
                shape === "torus"
                  ? "btn-primary text-sm"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Torus
            </button>
            <button
              type="button"
              onClick={() => setShape("box")}
              className={
                shape === "box"
                  ? "btn-primary text-sm"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Box
            </button>
            <button
              type="button"
              onClick={() => setShape("sphere")}
              className={
                shape === "sphere"
                  ? "btn-primary text-sm"
                  : "px-3 py-2 rounded-lg bg-slate-800 text-slate-300 text-sm border border-slate-700"
              }
            >
              Sphere
            </button>
            <span className="text-xs text-slate-400">Active focus: {shape}</span>
          </div>
        </div>
      </div>
    </div>
  );
}
