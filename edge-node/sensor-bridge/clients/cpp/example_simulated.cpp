// Example producer with a SIMULATED sine-wave sensor. No hardware involved.
// g++ -std=c++17 -O2 -Wall -Wextra example_simulated.cpp -o example -pthread
#include "sensbridge.hpp"

int main(int argc, char** argv) {
    sensbridge::Producer p("example-cpp", argc > 1 ? argv[1] : sensbridge::kDefaultSocket);
    p.add({"sine", "voltage", "Simulated \"sine\"", "V", {"a", "b"}, 100, true}, [] {
        double t = double(sensbridge::boottime_ns()) * 1e-9;
        return std::vector<double>{std::sin(t), std::cos(t)};
    });
    p.run();
}
