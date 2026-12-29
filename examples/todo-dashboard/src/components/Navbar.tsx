import { Link } from "react-router-dom";

export function Navbar() {
  return (
    <nav className="flex items-center justify-between px-6 py-4 bg-slate-900 border-b border-slate-700">
      <Link to="/" className="text-lg font-bold text-white no-underline">
        Todo Dashboard
      </Link>
      <div className="flex items-center gap-2">
        <Link to="/" className="nav-link">
          Tasks
        </Link>
        <Link to="/stats" className="nav-link">
          Stats
        </Link>
        <Link to="/about" className="nav-link">
          About
        </Link>
      </div>
    </nav>
  );
}
