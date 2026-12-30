import { describe, expect, it } from "vitest";
import { loadFailureMessage, shortFileName } from "./fileMessage.js";

describe("shortFileName", () => {
  it("keeps a name of up to 40 characters", () => {
    const name = `${"a".repeat(36)}.csv`;
    expect(shortFileName(name)).toBe(name);
  });

  it("keeps both ends of a longer one", () => {
    const short = shortFileName(`2026-01-01-${"long-".repeat(20)}pass-07.rrd`);
    expect([...short]).toHaveLength(40);
    expect(short.startsWith("2026-01-01-long-")).toBe(true);
    expect(short.endsWith("pass-07.rrd")).toBe(true);
  });
});

describe("loadFailureMessage", () => {
  it("names the file once when the reason starts with its name", () => {
    expect(loadFailureMessage("a.csv", "a.csv: unknown central body")).toBe(
      "Failed to load a.csv: unknown central body",
    );
  });

  it("leaves a reason that does not name the file as it is", () => {
    expect(loadFailureMessage("a.csv", "worker stopped")).toBe(
      "Failed to load a.csv: worker stopped",
    );
  });
});
