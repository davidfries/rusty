import { useState } from "react";
import auroraShader from "../shaders/aurora.wgsl?raw";

export function ShaderLabPage() {
  const [speed, setSpeed] = useState<number>(1.0);
  const [frequency, setFrequency] = useState<number>(4.0);
  const [glow, setGlow] = useState<number>(1.15);

  function applyPreset(nextSpeed: number, nextFreq: number, nextGlow: number) {
    setSpeed(nextSpeed);
    setFrequency(nextFreq);
    setGlow(nextGlow);
  }

  return (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between">
        <div>
          <h1 className="text-2xl font-bold text-white">WGSL Shader Lab</h1>
          <p className="text-sm text-slate-400">
            Live procedural aurora fragment shader bound to native uniforms.
          </p>
        </div>
        <div className="panel text-sm">
          <span className="text-slate-400">Uniforms: </span>
          <span className="text-sky-400 font-semibold">
            speed {speed} | freq {frequency} | glow {glow}
          </span>
        </div>
      </div>

      <WgslCanvas
        wgsl={auroraShader}
        vertexEntry="vs_main"
        fragmentEntry="fs_main"
        uniforms={{ speed: speed, frequency: frequency, glow: glow }}
        className="w-full h-[420px] rounded-xl border border-slate-700"
      />

      <div className="panel flex items-center justify-between gap-4">
        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => applyPreset(0.45, 3.0, 0.9)}
            className="btn-primary text-sm"
          >
            Calm
          </button>
          <button
            type="button"
            onClick={() => applyPreset(2.4, 5.0, 1.6)}
            className="px-4 py-2 rounded-lg bg-slate-800 text-slate-200 text-sm font-medium border border-slate-700"
          >
            Hyper
          </button>
          <button
            type="button"
            onClick={() => applyPreset(1.2, 8.5, 1.35)}
            className="px-4 py-2 rounded-lg bg-slate-800 text-slate-200 text-sm font-medium border border-slate-700"
          >
            High Freq
          </button>
        </div>
        <span className="text-xs text-slate-400">
          Bindings: u0=speed, u1=frequency, u2=glow
        </span>
      </div>
    </div>
  );
}
