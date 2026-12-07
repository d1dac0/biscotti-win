import { BrandMark } from "./BrandMark";

/**
 * Settings placeholder for P0. The real panes arrive with the Rust data layer
 * (epic #131, P1–P5); this keeps the route on-brand instead of empty.
 */
export function Settings() {
  return (
    <div className="scroll">
      <div className="home">
        <div className="home-column">
          <h1 className="settings-title">Settings</h1>
          <div className="settings-subtitle">
            Wired up with the Rust data layer
          </div>

          <section className="section">
            <div className="card">
              <div className="settings-row">
                <span className="settings-row-title">Appearance</span>
                <span className="settings-row-detail">Follows the system</span>
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Recordings</span>
                <span className="settings-row-detail">
                  %LOCALAPPDATA%\BiscottiWin
                </span>
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Transcription</span>
                <span className="settings-row-detail">Not wired yet</span>
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Summaries</span>
                <span className="settings-row-detail">Not wired yet</span>
              </div>
            </div>
          </section>

          <div className="brand-footer">
            <BrandMark height={16} />
            <span className="brand-footer-name">Biscotti</span>
            <span className="brand-footer-tagline">
              Total recall, total privacy.
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
