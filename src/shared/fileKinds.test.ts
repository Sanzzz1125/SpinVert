import { describe, expect, it } from "vitest";
import { commonKind, extOf } from "./fileKinds";

describe("fileKinds", () => {
  it("reads extensions from Unix and Windows paths", () => {
    expect(extOf("/Users/a/Photo.JPG")).toBe("jpg");
    expect(extOf("C:\\Docs\\report.final.docx")).toBe("docx");
    expect(extOf("/tmp/.hidden")).toBe("");
    expect(extOf("/tmp/folder")).toBe("");
  });

  it("finds a single shared kind, else null", () => {
    expect(commonKind(["/a.jpg", "/b.HEIC"])).toBe("photo");
    expect(commonKind(["/a.mp3"])).toBe("music");
    expect(commonKind(["/a.jpg", "/b.mp4"])).toBeNull();
    expect(commonKind(["/a.pdf"])).toBeNull();
    expect(commonKind([])).toBeNull();
  });
});
