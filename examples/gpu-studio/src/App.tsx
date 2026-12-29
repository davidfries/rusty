import "./App.css";
import { BrowserRouter, Route, Routes } from "react-router-dom";
import { Navbar } from "./components/Navbar";
import { ScenePage } from "./pages/ScenePage";
import { ShaderLabPage } from "./pages/ShaderLabPage";

export default function App() {
  return (
    <BrowserRouter>
      <div className="app-shell">
        <Navbar />
        <main className="p-6 max-w-4xl mx-auto w-full">
          <Routes>
            <Route path="/" element={<ScenePage />} />
            <Route path="/shader" element={<ShaderLabPage />} />
          </Routes>
        </main>
      </div>
    </BrowserRouter>
  );
}
