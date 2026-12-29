import { Link } from "react-router-dom";

export function Navbar() {
  return (
    <nav className="flex items-center justify-between px-6 py-4 bg-slate-900 border-b border-slate-700">
      <Link to="/" className="text-lg font-bold text-white no-underline">
        GPU Studio
      </Link>
      <div className="flex items-center gap-2">
        <Link to="/" className="nav-link">
          3D Scene
        </Link>
        <Link to="/shader" className="nav-link">
          WGSL Shader Lab
        </Link>
      </div>
    </nav>
  );
}
