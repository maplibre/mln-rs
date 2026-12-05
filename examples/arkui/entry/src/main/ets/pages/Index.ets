// The app's page: a full-screen map on an XComponent, a menu of the styles in
// examples/styles.json, and the map's status.

import { SymbolGlyphModifier } from '@ohos.arkui.modifier';
import { MapGestures } from '../map/gestures';
import { MapController, Status } from '../map/MapController';
import { Style, Styles } from '../map/styles';

/**
 * Reports the XComponent's surface to the map's controller. The surface's
 * size is in physical pixels, and the map's in virtual pixels.
 */
class MapSurfaceController extends XComponentController {
  private readonly map: MapController;
  private readonly context: UIContext;

  constructor(map: MapController, context: UIContext) {
    super();
    this.map = map;
    this.context = context;
  }

  onSurfaceCreated(surfaceId: string): void {
    this.map.surfaceAvailable(BigInt(surfaceId));
  }

  onSurfaceChanged(surfaceId: string, rect: SurfaceRect): void {
    this.map.setSize({
      width: Math.max(1, Math.round(this.context.px2vp(rect.surfaceWidth))),
      height: Math.max(1, Math.round(this.context.px2vp(rect.surfaceHeight))),
    });
  }

  onSurfaceDestroyed(surfaceId: string): void {
    this.map.surfaceLost(BigInt(surfaceId));
  }
}

@Entry
@Component
struct Index {
  private readonly styles: Styles = new Styles(this.getUIContext().getHostContext()!);
  @State style: Style = this.styles.default;
  @State status: Status = { message: '', error: false };
  private map: MapController = new MapController(this.style, this.getUIContext().vp2px(1), (status: Status) => {
    this.status = status;
  });
  private surface: MapSurfaceController = new MapSurfaceController(this.map, this.getUIContext());
  private gestures: MapGestures = new MapGestures(() => this.map.currentRecognizer, this.getUIContext());
  /** The menu's options: each style, by its name and its provider's. */
  private readonly options: SelectOption[] = this.styles.all.map((style: Style): SelectOption => {
    const option: SelectOption = { value: style.name === style.provider ? style.name : `${style.name} · ${style.provider}` };
    return option;
  });

  aboutToAppear(): void {
    this.map.start();
  }

  aboutToDisappear(): void {
    this.map.dispose();
  }

  build() {
    Stack({ alignContent: Alignment.TopStart }) {
      XComponent({ type: XComponentType.SURFACE, controller: this.surface })
        .width('100%')
        .height('100%')
        .onTouch((event: TouchEvent) => this.gestures.onTouch(event))
      Select(this.options)
        .selected(this.styles.all.indexOf(this.style))
        .value(this.style.name)
        .font({ size: 16, weight: FontWeight.Medium })
        .fontColor(this.style.dark ? '#e7eaf0' : '#1d2430')
        .arrowModifier(new SymbolGlyphModifier().fontColor([this.style.dark ? '#e7eaf0' : '#1d2430']))
        .backgroundColor(this.style.dark ? '#eb181b21' : '#f0ffffff')
        .borderRadius(10)
        .margin({ left: 12, top: 48 })
        .onSelect((index: number) => {
          this.style = this.styles.all[index];
          this.map.setStyle(this.style);
        })
      Column() {
        if (this.status.message !== '') {
          Text(this.status.message)
            .fontSize(15)
            .fontColor(this.status.error ? '#b42318' : (this.style.dark ? '#e7eaf0' : '#1d2430'))
            .backgroundColor(this.style.dark ? '#eb181b21' : '#f0ffffff')
            .borderRadius(8)
            .padding({ left: 14, right: 14, top: 8, bottom: 8 })
            .margin({ bottom: 48 })
            .constraintSize({ maxWidth: '90%' })
        }
      }
      .width('100%')
      .height('100%')
      .justifyContent(FlexAlign.End)
      .hitTestBehavior(HitTestMode.None)
    }
    .width('100%')
    .height('100%')
    .backgroundColor('#808080')
  }
}
