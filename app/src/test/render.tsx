import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import App from "../App";
import { TableRectContext } from "../components/TrackTable";

export { resetStores } from "./resetStores";

/** A viewport tall enough for every fixture row. */
export const TEST_RECT = { width: 1200, height: 600 };

/** Renders the whole app against the mocked backend and waits for the library. */
export async function renderApp() {
  const user = userEvent.setup();
  const result = render(
    <TableRectContext.Provider value={TEST_RECT}>
      <App />
    </TableRectContext.Provider>,
  );
  await screen.findByRole("navigation", { name: "Main" });
  return { user, ...result };
}
