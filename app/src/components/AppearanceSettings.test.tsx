import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { setTheme } from "../store/theme";
import { AppearanceCard } from "./AppearanceSettings";

afterEach(() => {
  setTheme("overtone");
  localStorage.clear();
});

it("switches the app to the chosen theme", () => {
  render(<AppearanceCard />);
  const instrument = screen.getByRole("radio", { name: "Instrument" });
  expect(screen.getByRole("radio", { name: "Overtone" })).toBeChecked();

  fireEvent.click(instrument);

  expect(instrument).toBeChecked();
  expect(document.documentElement.dataset.theme).toBe("instrument");
});

it("offers the light Sleeve theme", () => {
  render(<AppearanceCard />);

  fireEvent.click(screen.getByRole("radio", { name: "Sleeve" }));

  expect(screen.getByRole("radio", { name: "Sleeve" })).toBeChecked();
  expect(document.documentElement.dataset.theme).toBe("sleeve");
});
