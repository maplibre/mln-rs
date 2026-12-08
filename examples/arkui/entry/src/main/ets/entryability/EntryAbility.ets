// The app's ability, which shows its one page.

import UIAbility from '@ohos.app.ability.UIAbility';
import window from '@ohos.window';

export default class EntryAbility extends UIAbility {
  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Index', (error) => {
      if (error.code !== 0) {
        console.error(`MapLibre: the page didn't load: ${error.message}`);
      }
    });
  }
}
