// Calls the library through the binding, and exits with 0 when it answers.

#include <maplibre_native.hpp>

int main() {
  mln::check_version();
  const mln::StyleExpression sum(R"(["+", 1, 2])");
  return sum.evaluate() == "3.0" ? 0 : 1;
}
