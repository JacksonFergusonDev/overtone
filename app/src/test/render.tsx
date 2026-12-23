import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import { setView, useUi } from "../store/ui";
import { TableRectContext } from "../components/TrackTable";

export { resetStores } from "./resetStores";

/** A viewport tall enough for every fixture row. */
export const TEST_RECT = { width: 1200, height: 600 };

/** Renders the app, opening All Tracks for tests that exercise the table. */
export async function renderApp({ startAtHome = false } = {}) {
  if (!startAtHome && useUi.getState().view === "vibes") setView("library");
  const user = userEvent.setup();
  const result = render(
    <TableRectContext.Provider value={TEST_RECT}>
      <App />
    </TableRectContext.Provider>,
  );
  await screen.findByRole("navigation", { name: "Main" });
  return { user, ...result };
}
