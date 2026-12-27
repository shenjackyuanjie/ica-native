import { DefaultXComponent } from "@ohos-rs/ability";

@Entry
@Component
struct Index {
  build() {
    RelativeContainer() {
      DefaultXComponent({ moduleName: "ica_native_ohos_shell" })
        .width("100%")
        .height("100%")
    }
    .width("100%")
    .height("100%");
  }
}
