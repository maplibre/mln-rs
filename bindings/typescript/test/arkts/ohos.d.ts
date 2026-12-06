// What the ArkTS runner uses of OpenHarmony's system modules and hypium,
// whose own declarations are ArkTS sources that TypeScript can't read.

declare module "@ohos.app.ability.UIAbility" {
  export default class UIAbility {}
}

declare module "@ohos.app.ability.abilityDelegatorRegistry" {
  interface AbilityDelegator {
    printSync(message: string): void;
    getAppContext(): { readonly tempDir: string };
  }
  const registry: {
    getAbilityDelegator(): AbilityDelegator;
    getArguments(): {
      readonly bundleName: string;
      readonly parameters: Record<string, string | undefined>;
    };
  };
  export default registry;
}

declare module "@ohos.file.fs" {
  interface File {
    readonly fd: number;
  }
  const fs: {
    mkdtempSync(prefix: string): string;
    openSync(path: string, mode: number): File;
    writeSync(fd: number, text: string): number;
    closeSync(file: File): void;
    readonly OpenMode: {
      readonly WRITE_ONLY: number;
      readonly CREATE: number;
      readonly TRUNC: number;
    };
  };
  export default fs;
}

declare module "@ohos/hypium" {
  export function describe(name: string, body: () => void): void;
  export function it(
    name: string,
    filter: number,
    body: () => Promise<void>,
    timeout?: number,
  ): void;
  export function expect(actual: unknown): {
    assertEqual(expected: unknown): void;
  };
  export const Hypium: {
    hypiumTest(
      delegator: unknown,
      parameters: unknown,
      suites: () => void,
    ): void;
  };
}
