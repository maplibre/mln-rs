// Sets the C library up with the app, as mln_android_init() does, for
// MainActivity: the library needs the app's Java VM and Context, which only
// the app's Java side has. The Dart binding's build hook bundles the library
// in the app, where this finds it.

#include <dlfcn.h>
#include <jni.h>

#include "maplibre_native_c/platform/android.h"

JNIEXPORT jstring JNICALL
Java_org_maplibre_mln_example_flutter_MainActivity_initMapLibre(
  JNIEnv* env, jclass activity, jobject context
) {
  (void)activity;
  void* library = dlopen("libmaplibre_native_c.so", RTLD_NOW);
  if (library == NULL) return (*env)->NewStringUTF(env, dlerror());
  __typeof__(&mln_android_init) init = dlsym(library, "mln_android_init");
  if (init == NULL) return (*env)->NewStringUTF(env, dlerror());
  mln_diagnostic diagnostic = {.size = sizeof diagnostic};
  if (init(env, context, &diagnostic) != MLN_STATUS_OK) {
    return (*env)->NewStringUTF(env, diagnostic.message);
  }
  return NULL;
}
